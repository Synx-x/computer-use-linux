//! Desktop operations that sit beside pointer and keyboard control: the
//! launcher, volume, power profile, dock, wallpaper and similar shell actions.
//!
//! The operations come from a backend that publishes a manifest. The backend is
//! Ryoku's `ryoku agent` CLI, or any binary named by `COMPUTER_USE_LINUX_DESKTOP_OPS`
//! that speaks the same `manifest` and `run [--confirm] <operation> [args...]`
//! subcommands. Every operation carries an access level. `read` and `change`
//! run at once. `confirm` refuses until the caller passes `confirm: true`,
//! which a host should only do after the person approves.

use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use tokio::process::Command;

const BACKEND_ENV: &str = "COMPUTER_USE_LINUX_DESKTOP_OPS";
const DEFAULT_BACKEND: &str = "ryoku";
const RUN_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_ARGS: usize = 8;
const MAX_ARG_LEN: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct OpArgument {
    pub name: String,
    #[serde(default, rename = "type")]
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Operation {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub access: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub hint: Option<String>,
    #[serde(default)]
    pub arguments: Vec<OpArgument>,
}

#[derive(Debug, Deserialize)]
struct Manifest {
    #[serde(default)]
    operations: Vec<Operation>,
}

/// Operations this server does not already provide. The backend's own
/// `computer` group (screenshots, pointer, keyboard) duplicates our tools.
pub(crate) fn parse_manifest(json: &str) -> Result<Vec<Operation>> {
    let manifest: Manifest =
        serde_json::from_str(json).context("desktop ops manifest is not valid JSON")?;
    Ok(manifest
        .operations
        .into_iter()
        .filter(|op| op.source != "computer")
        .collect())
}

/// Refuse a call before it reaches the backend.
pub(crate) fn check_call(op: &Operation, args: &[String], confirm: bool) -> Result<()> {
    if args.len() > MAX_ARGS || args.len() > op.arguments.len() {
        bail!(
            "{} takes {} argument(s), got {}",
            op.id,
            op.arguments.len(),
            args.len()
        );
    }
    if let Some(bad) = args
        .iter()
        .find(|arg| arg.len() > MAX_ARG_LEN || arg.contains('\0'))
    {
        bail!("argument of {} bytes is refused", bad.len());
    }
    match op.access.as_str() {
        "read" | "change" => Ok(()),
        "confirm" if confirm => Ok(()),
        "confirm" => bail!(
            "{} needs the person's approval. Ask them, then call again with confirm: true.",
            op.id
        ),
        other => bail!("{} has unknown access level {other:?}: refusing", op.id),
    }
}

fn backend() -> String {
    std::env::var(BACKEND_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_BACKEND.to_string())
}

fn base_command() -> Command {
    let mut command = Command::new(backend());
    command.arg("agent").kill_on_drop(true);
    command
}

pub(crate) async fn list() -> Result<Vec<Operation>> {
    let mut command = base_command();
    command.arg("manifest");
    let output = crate::command_runner::output_with_timeout(command, "desktop ops manifest", RUN_TIMEOUT)
        .await
        .with_context(|| format!("desktop ops backend {:?} is not available", backend()))?;
    if !output.status.success() {
        bail!(
            "desktop ops manifest failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    parse_manifest(&String::from_utf8_lossy(&output.stdout))
}

/// Looks up an operation and applies the access gate, without running it.
pub(crate) async fn prepare(operation: &str, args: &[String], confirm: bool) -> Result<Operation> {
    let ops = list().await?;
    let op = ops
        .into_iter()
        .find(|op| op.id == operation)
        .with_context(|| format!("unknown desktop operation {operation:?}: call with action list"))?;
    check_call(&op, args, confirm)?;
    Ok(op)
}

/// Runs an operation that [`prepare`] accepted.
pub(crate) async fn execute(op: &Operation, args: &[String]) -> Result<String> {
    let mut command = base_command();
    command.arg("run");
    if op.access == "confirm" {
        command.arg("--confirm");
    }
    // The backend parses options only before the operation id, so every
    // argument after it stays positional, even one that starts with a dash.
    command.arg(&op.id).args(args);
    let output = crate::command_runner::output_with_timeout(command, "desktop ops run", RUN_TIMEOUT).await?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        bail!("{} failed: {}", op.id, if stderr.is_empty() { stdout } else { stderr });
    }
    Ok(stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(access: &str, args: usize) -> Operation {
        Operation {
            id: "audio.volume".into(),
            label: String::new(),
            access: access.into(),
            source: "desktop".into(),
            hint: None,
            arguments: (0..args)
                .map(|n| OpArgument { name: format!("a{n}"), kind: String::new() })
                .collect(),
        }
    }

    #[test]
    fn manifest_drops_the_backends_own_computer_group() {
        let json = r#"{"operations":[
            {"id":"pointer.click","access":"change","source":"computer"},
            {"id":"audio.volume","access":"change","source":"desktop","arguments":[{"name":"volume","type":"percent"}]}]}"#;
        let ops = parse_manifest(json).unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].id, "audio.volume");
        assert_eq!(ops[0].arguments[0].kind, "percent");
    }

    #[test]
    fn read_and_change_run_without_confirm() {
        assert!(check_call(&op("read", 0), &[], false).is_ok());
        assert!(check_call(&op("change", 1), &["50".into()], false).is_ok());
    }

    #[test]
    fn confirm_level_refuses_until_confirmed() {
        let shutdown = op("confirm", 0);
        assert!(check_call(&shutdown, &[], false).is_err());
        assert!(check_call(&shutdown, &[], true).is_ok());
    }

    #[test]
    fn unknown_access_level_is_refused_even_when_confirmed() {
        assert!(check_call(&op("root", 0), &[], true).is_err());
    }

    #[test]
    fn too_many_or_oversized_arguments_are_refused() {
        assert!(check_call(&op("change", 1), &["1".into(), "2".into()], false).is_err());
        assert!(check_call(&op("change", 1), &["x".repeat(MAX_ARG_LEN + 1)], false).is_err());
        assert!(check_call(&op("change", 1), &["a\0b".into()], false).is_err());
    }
}
