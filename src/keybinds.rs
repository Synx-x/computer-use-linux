//! The key chord behind a desktop shell operation, read from the reader's own
//! Hyprland files instead of a fixed table.
//!
//! Ryoku ships its chords in `hypr/modules/binds.lua`. The reader moves one
//! through Settings, which writes `hypr/rebinds.lua` as a table of
//! `shipped chord = their chord`. The overlay shows the chord that the
//! reader's keyboard really has for the action. When the files are not there,
//! no chord is shown: a wrong one would be worse than none.

use std::{
    env,
    path::{Path, PathBuf},
};

/// What a chord does, as the shipped bind file writes it.
enum Action {
    /// `hl.dsp.global("ryoku:<name>")`.
    Global(&'static str),
    /// `hl.dsp.exec_cmd("<command>")`.
    Exec(&'static str),
}

fn action_for(operation: &str) -> Option<(Action, &'static str)> {
    Some(match operation {
        "shell.launcher" => (Action::Global("launcher"), "App launcher"),
        "shell.overview" => (Action::Global("overview"), "Workspace overview"),
        "shell.settings" => (Action::Exec("ryoku-shell hub open"), "Ryoku settings"),
        "session.lock" => (Action::Exec("ryoku-shell lock"), "Lock screen"),
        _ => return None,
    })
}

/// The chord of an operation under the user's live config, with a short name for it.
pub(crate) fn chord_for(operation: &str) -> Option<(String, &'static str)> {
    let config = env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    chord_in(&config.join("hypr"), operation)
}

fn chord_in(hypr: &Path, operation: &str) -> Option<(String, &'static str)> {
    let (action, label) = action_for(operation)?;
    let binds = std::fs::read_to_string(hypr.join("modules/binds.lua")).ok()?;
    let shipped = shipped_chord(&binds, &action)?;
    let rebinds = std::fs::read_to_string(hypr.join("rebinds.lua")).unwrap_or_default();
    let live = rebound(&rebinds, &shipped).unwrap_or(shipped);
    Some((display(&live), label))
}

/// Value of `local mod = "X"`, or `SUPER`.
fn modifier(binds: &str) -> String {
    binds
        .lines()
        .find_map(|line| {
            let rest = line.trim().strip_prefix("local mod")?.trim().strip_prefix('=')?;
            quoted(rest).map(str::to_string)
        })
        .unwrap_or_else(|| "SUPER".to_string())
}

/// The text inside the first pair of double quotes.
fn quoted(text: &str) -> Option<&str> {
    let start = text.find('"')? + 1;
    let end = start + text[start..].find('"')?;
    Some(&text[start..end])
}

/// The chord of the first `hl.bind` that runs `action`.
fn shipped_chord(binds: &str, action: &Action) -> Option<String> {
    let mod_key = modifier(binds);
    binds.lines().find_map(|line| {
        let line = line.trim();
        let rest = line.strip_prefix("hl.bind(K(")?;
        let (chord_expr, rest) = rest.split_once(')')?;
        let runs = match action {
            Action::Global(name) => {
                let wanted = format!("ryoku:{name}");
                rest.split_once("hl.dsp.global(")
                    .and_then(|(_, tail)| quoted(tail))
                    .is_some_and(|found| found == wanted)
            }
            Action::Exec(command) => rest
                .split_once("hl.dsp.exec_cmd(")
                .and_then(|(_, tail)| quoted(tail))
                .is_some_and(|found| found == *command),
        };
        if !runs {
            return None;
        }
        let mut chord = String::new();
        for part in chord_expr.split("..").map(str::trim) {
            if part == "mod" {
                chord.push_str(&mod_key);
            } else {
                chord.push_str(quoted(part)?);
            }
        }
        Some(chord)
    })
}

/// The user's chord for a shipped one, from `["SHIPPED"] = "THEIRS"` lines.
fn rebound(rebinds: &str, shipped: &str) -> Option<String> {
    rebinds.lines().find_map(|line| {
        let line = line.trim().strip_prefix('[')?;
        let (from, rest) = line.split_once(']')?;
        let to = quoted(rest.trim().strip_prefix('=')?)?;
        (quoted(from)? == shipped).then(|| to.to_string())
    })
}

/// `SUPER + ALT + comma` as the keys show: `Super+Alt+,`.
fn display(chord: &str) -> String {
    chord
        .split('+')
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(|key| match key.to_ascii_lowercase().as_str() {
            "super" | "win" => "Super".to_string(),
            "ctrl" | "control" => "Ctrl".to_string(),
            "alt" => "Alt".to_string(),
            "shift" => "Shift".to_string(),
            "comma" => ",".to_string(),
            "period" => ".".to_string(),
            "slash" => "/".to_string(),
            "backslash" => "\\".to_string(),
            "escape" => "Esc".to_string(),
            "return" => "Enter".to_string(),
            other => {
                let mut chars = other.chars();
                chars
                    .next()
                    .map(|first| first.to_uppercase().chain(chars).collect())
                    .unwrap_or_default()
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    const BINDS: &str = r#"
local mod = "SUPER"
hl.bind(K(mod .. " + Space"),     hl.dsp.global("ryoku:launcher"))                 -- open the app launcher
hl.bind(K("ALT + Space"),         hl.dsp.global("ryoku:ask"))                      -- ask
hl.bind(K(mod .. " + L"),         hl.dsp.exec_cmd("ryoku-shell lock"))             -- lock the screen
hl.bind(K(mod .. " + Tab"),       hl.dsp.global("ryoku:overview"))
hl.bind(K(mod .. " + ALT + Tab"), hl.dsp.global("ryoku:overview"))
hl.bind(K(mod .. " + comma"),     hl.dsp.exec_cmd("ryoku-shell hub open"))     -- ryoku settings
"#;

    fn config(binds: Option<&str>, rebinds: Option<&str>) -> PathBuf {
        let dir = env::temp_dir().join(format!("cul-keybinds-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("modules")).unwrap();
        if let Some(binds) = binds {
            std::fs::write(dir.join("modules/binds.lua"), binds).unwrap();
        }
        if let Some(rebinds) = rebinds {
            std::fs::write(dir.join("rebinds.lua"), rebinds).unwrap();
        }
        dir
    }

    #[test]
    fn reads_the_shipped_chord_of_each_action() {
        let dir = config(Some(BINDS), None);
        assert_eq!(chord_in(&dir, "shell.launcher"), Some(("Super+Space".into(), "App launcher")));
        assert_eq!(chord_in(&dir, "shell.overview"), Some(("Super+Tab".into(), "Workspace overview")));
        assert_eq!(chord_in(&dir, "shell.settings"), Some(("Super+,".into(), "Ryoku settings")));
        assert_eq!(chord_in(&dir, "session.lock"), Some(("Super+L".into(), "Lock screen")));
    }

    #[test]
    fn a_rebound_chord_wins_over_the_shipped_one() {
        let rebinds = "-- Generated\nreturn {\n\t[\"ALT + Space\"] = \"ALT + Z\",\n\t[\"SUPER + L\"] = \"SUPER + M\",\n}\n";
        let dir = config(Some(BINDS), Some(rebinds));
        assert_eq!(chord_in(&dir, "session.lock").unwrap().0, "Super+M");
        // Rebinding another action leaves this one alone.
        assert_eq!(chord_in(&dir, "shell.launcher").unwrap().0, "Super+Space");
    }

    #[test]
    fn no_chord_without_the_files_or_for_other_operations() {
        assert_eq!(chord_in(&config(None, None), "shell.launcher"), None);
        assert_eq!(chord_in(&config(Some(BINDS), None), "audio.volume"), None);
        assert_eq!(chord_in(&config(Some("-- empty"), None), "shell.launcher"), None);
    }

    #[test]
    fn this_machines_real_files_give_a_chord_when_present() {
        let Some(config) = env::var_os("HOME").map(|home| PathBuf::from(home).join(".config/hypr")) else {
            return;
        };
        if !config.join("modules/binds.lua").exists() {
            return;
        }
        for op in ["shell.launcher", "shell.overview", "shell.settings", "session.lock"] {
            println!("{op}: {:?}", chord_in(&config, op));
        }
        let (chord, label) = chord_in(&config, "shell.launcher").expect("a launcher chord");
        assert!(chord.contains('+') || chord.len() > 1, "{chord}");
        assert_eq!(label, "App launcher");
    }
}
