//! Bounded press-and-hold for keys and pointer buttons.
//!
//! A hold sends a "down" event through ydotool and records the matching "up"
//! event. Three paths release it, whichever comes first:
//!
//! 1. an explicit `input_up` or `release_all` call;
//! 2. an in-process deadline task;
//! 3. a detached watchdog process that sends the "up" event at the deadline.
//!
//! The watchdog runs in its own process group, so it survives the server being
//! killed mid-hold. Without it, a `SIGKILL` between "down" and "up" would leave
//! the key pressed on ydotoold's virtual device. An extra "up" event after the
//! key is already up does nothing, so overlap between the paths is harmless.

use std::{
    collections::BTreeMap,
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// The longest hold any caller can request. Matches DeskDive's hard cap.
pub(crate) const MAX_HOLD_MS: u64 = 1000;
/// The hold used when the caller names no duration.
pub(crate) const DEFAULT_HOLD_MS: u64 = 1000;

/// One input that can be held.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum HoldInput {
    /// A Linux input-event key code, as ydotool's `key` command takes it.
    Key(u16),
    /// A pointer button, as ydotool's `click` command numbers it.
    Button(HoldButton),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum HoldButton {
    Left,
    Right,
    Middle,
}

impl HoldButton {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "middle" => Some(Self::Middle),
            _ => None,
        }
    }

    /// ydotool `click` numbers buttons 0, 1 and 2, then adds 0x40 for down
    /// and 0x80 for up.
    fn index(self) -> u8 {
        match self {
            Self::Left => 0,
            Self::Right => 1,
            Self::Middle => 2,
        }
    }
}

impl HoldInput {
    /// A stable label used as the registry key and in tool output.
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Key(code) => format!("key:{code}"),
            Self::Button(button) => format!("button:{}", format!("{button:?}").to_ascii_lowercase()),
        }
    }

    pub(crate) fn down_args(&self) -> Vec<String> {
        match self {
            Self::Key(code) => vec!["key".into(), format!("{code}:1")],
            Self::Button(button) => vec!["click".into(), format!("0x{:02x}", 0x40 | button.index())],
        }
    }

    pub(crate) fn up_args(&self) -> Vec<String> {
        match self {
            Self::Key(code) => vec!["key".into(), format!("{code}:0")],
            Self::Button(button) => vec!["click".into(), format!("0x{:02x}", 0x80 | button.index())],
        }
    }
}

/// Clamp a requested hold to `1..=MAX_HOLD_MS`. Zero or no value means the default.
pub(crate) fn clamp_hold_ms(requested: Option<u64>) -> u64 {
    match requested {
        None | Some(0) => DEFAULT_HOLD_MS,
        Some(ms) => ms.min(MAX_HOLD_MS),
    }
}

/// Build the shell script the watchdog runs: sleep for the hold, then release.
/// Every argument is single-quoted, so no value reaches the shell unescaped.
pub(crate) fn watchdog_script(executable: &Path, up_args: &[String], hold_ms: u64) -> String {
    let seconds = format!("{}.{:03}", hold_ms / 1000, hold_ms % 1000);
    let mut script = format!("sleep {seconds}; exec {}", shell_quote(&executable.display().to_string()));
    for arg in up_args {
        script.push(' ');
        script.push_str(&shell_quote(arg));
    }
    script
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// A hold in progress.
#[derive(Debug)]
pub(crate) struct HeldInput {
    pub(crate) input: HoldInput,
    pub(crate) since: Instant,
    pub(crate) hold_ms: u64,
    /// The watchdog process id, when one started.
    pub(crate) watchdog: Option<u32>,
    /// Bumped on every new hold of the same input, so a stale deadline task
    /// never releases a later hold.
    pub(crate) generation: u64,
}

/// Every input currently held by this server.
#[derive(Debug, Default)]
pub(crate) struct HoldRegistry {
    held: Mutex<BTreeMap<String, HeldInput>>,
    generation: Mutex<u64>,
}

impl HoldRegistry {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Record a new hold and return its generation. A previous hold of the
    /// same input is replaced, and its watchdog is returned so the caller can
    /// stop it.
    pub(crate) fn insert(&self, input: HoldInput, hold_ms: u64, watchdog: Option<u32>) -> (u64, Option<u32>) {
        let generation = {
            let mut next = self.generation.lock().unwrap_or_else(|e| e.into_inner());
            *next += 1;
            *next
        };
        let label = input.label();
        let previous = self
            .held
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(label, HeldInput { input, since: Instant::now(), hold_ms, watchdog, generation });
        (generation, previous.and_then(|held| held.watchdog))
    }

    /// Remove one hold. With `generation`, remove it only if it is still that hold.
    pub(crate) fn take(&self, input: &HoldInput, generation: Option<u64>) -> Option<HeldInput> {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        let label = input.label();
        match (held.get(&label), generation) {
            (Some(entry), Some(wanted)) if entry.generation != wanted => None,
            (Some(_), _) => held.remove(&label),
            (None, _) => None,
        }
    }

    pub(crate) fn take_all(&self) -> Vec<HeldInput> {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *held).into_values().collect()
    }

    pub(crate) fn labels(&self) -> Vec<String> {
        self.held.lock().unwrap_or_else(|e| e.into_inner()).keys().cloned().collect()
    }
}

/// Start a detached watchdog that releases `input` after `hold_ms`.
pub(crate) fn spawn_watchdog(
    executable: &Path,
    socket: Option<&str>,
    input: &HoldInput,
    hold_ms: u64,
) -> std::io::Result<u32> {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(watchdog_script(executable, &input.up_args(), hold_ms))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // A new process group: a signal to the server's group never reaches it.
        .process_group(0);
    if let Some(socket) = socket {
        command.env("YDOTOOL_SOCKET", socket);
    }
    let child = command.spawn()?;
    Ok(child.id())
}

/// Stop a watchdog that is no longer needed. A missing process is not an error.
pub(crate) fn stop_watchdog(pid: u32) {
    // The watchdog leads its own process group, so signal the whole group.
    // That also stops its `sleep` child.
    let Ok(pid) = i32::try_from(pid) else { return };
    unsafe {
        libc::kill(-pid, libc::SIGTERM);
    }
}

/// Read the pointer position from Hyprland, in global layout pixels.
pub(crate) fn parse_hyprctl_cursorpos(output: &str) -> Option<(i32, i32)> {
    let (x, y) = output.trim().split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// Ask Hyprland for the pointer position. Returns `None` off Hyprland.
pub(crate) fn hyprland_pointer_position() -> Option<(i32, i32)> {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let output = Command::new("hyprctl").arg("cursorpos").stdin(Stdio::null()).output().ok()?;
    if !output.status.success() {
        return None;
    }
    parse_hyprctl_cursorpos(&String::from_utf8_lossy(&output.stdout))
}

/// How long until a hold that started at `since` reaches its deadline.
pub(crate) fn remaining(since: Instant, hold_ms: u64) -> Duration {
    Duration::from_millis(hold_ms).saturating_sub(since.elapsed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_events_use_ydotool_keycode_syntax() {
        let input = HoldInput::Key(42);
        assert_eq!(input.down_args(), ["key", "42:1"]);
        assert_eq!(input.up_args(), ["key", "42:0"]);
        assert_eq!(input.label(), "key:42");
    }

    #[test]
    fn button_events_use_ydotool_click_flags() {
        assert_eq!(HoldInput::Button(HoldButton::Left).down_args(), ["click", "0x40"]);
        assert_eq!(HoldInput::Button(HoldButton::Left).up_args(), ["click", "0x80"]);
        assert_eq!(HoldInput::Button(HoldButton::Right).down_args(), ["click", "0x41"]);
        assert_eq!(HoldInput::Button(HoldButton::Middle).up_args(), ["click", "0x82"]);
        assert_eq!(HoldInput::Button(HoldButton::Right).label(), "button:right");
    }

    #[test]
    fn hold_duration_is_capped_at_one_second() {
        assert_eq!(clamp_hold_ms(None), DEFAULT_HOLD_MS);
        assert_eq!(clamp_hold_ms(Some(0)), DEFAULT_HOLD_MS);
        assert_eq!(clamp_hold_ms(Some(200)), 200);
        assert_eq!(clamp_hold_ms(Some(60_000)), MAX_HOLD_MS);
    }

    #[test]
    fn watchdog_script_quotes_every_argument() {
        let script = watchdog_script(Path::new("/usr/bin/ydo'tool"), &["key".into(), "42:0".into()], 250);
        assert_eq!(script, r"sleep 0.250; exec '/usr/bin/ydo'\''tool' 'key' '42:0'");
    }

    #[test]
    fn a_stale_deadline_never_releases_a_newer_hold() {
        let registry = HoldRegistry::default();
        let (first, _) = registry.insert(HoldInput::Key(42), 1000, None);
        let (second, replaced) = registry.insert(HoldInput::Key(42), 1000, Some(7));
        assert_eq!(replaced, None);
        assert!(registry.take(&HoldInput::Key(42), Some(first)).is_none());
        assert_eq!(registry.take(&HoldInput::Key(42), Some(second)).map(|h| h.watchdog), Some(Some(7)));
    }

    #[test]
    fn take_all_empties_the_registry() {
        let registry = HoldRegistry::default();
        registry.insert(HoldInput::Key(42), 1000, None);
        registry.insert(HoldInput::Button(HoldButton::Left), 1000, None);
        assert_eq!(registry.labels(), ["button:left", "key:42"]);
        assert_eq!(registry.take_all().len(), 2);
        assert!(registry.labels().is_empty());
    }

    #[test]
    fn hyprctl_cursorpos_parses() {
        assert_eq!(parse_hyprctl_cursorpos("1280, 720\n"), Some((1280, 720)));
        assert_eq!(parse_hyprctl_cursorpos("-5,3"), Some((-5, 3)));
        assert_eq!(parse_hyprctl_cursorpos("nope"), None);
    }

    #[test]
    fn watchdog_releases_after_the_deadline_even_when_detached() {
        // `true` stands in for ydotool: the test checks only that the detached
        // process runs to completion on its own.
        let pid = spawn_watchdog(Path::new("/bin/true"), None, &HoldInput::Key(42), 50).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        let alive = unsafe { libc::kill(pid as i32, 0) } == 0;
        // A finished child of this test process is a zombie until reaped, so
        // reap it before judging. `waitpid` with WNOHANG reports it as done.
        let mut status = 0;
        let reaped = unsafe { libc::waitpid(pid as i32, &mut status, libc::WNOHANG) };
        assert!(reaped == pid as i32 || !alive, "watchdog still running after its deadline");
    }

    #[test]
    fn stopping_a_watchdog_prevents_the_release() {
        // `true` stands in for ydotool. Stopped before its 300 ms deadline, the
        // watchdog must end by signal, never by running the release.
        let pid = spawn_watchdog(Path::new("/bin/true"), None, &HoldInput::Key(42), 300).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        stop_watchdog(pid);
        let mut status = 0;
        unsafe { libc::waitpid(pid as i32, &mut status, 0) };
        assert!(libc::WIFSIGNALED(status), "watchdog exited normally instead of being stopped");
    }
}
