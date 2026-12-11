//! Compact shell output for Claude Code in Autopilot, with the bundled RTK OSS edition
//! (Apache-2.0, `resources/rtk/<target>/`). RTK's own `PreToolUse` hook rewrites a known command
//! (`cargo test`, `git status`, …) to `rtk <command>`, which runs it unchanged and prints a
//! compact view of its output; unknown commands pass through. Measured in Round 4 (Claude,
//! 3 repetitions, 9/9 correct in both arms): tool calls −15% (95% CI −27%…−2%), −20% on the
//! shell-heavy tasks. No effect on Codex or OpenCode, so only Claude uses it.
//!
//! Autopilot only: Read only and File edits run Claude with `--restricted`, without hooks, and
//! Ask first must show the user the command they approve, not a rewrite. No telemetry; RTK's
//! savings history stays in Lumen's data folder.
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::models::AccessMode;

fn target() -> String {
    let os = match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        v => v,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        v => v,
    };
    format!("{os}-{arch}")
}

/// The bundled RTK, if this platform has one.
pub fn executable() -> Option<PathBuf> {
    let file = if cfg!(windows) { "rtk.exe" } else { "rtk" };
    let relative = PathBuf::from("resources/rtk").join(target()).join(file);
    [
        crate::browser::resource_root().map(|p| p.join(&relative)),
        Some(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(&relative),
        ),
    ]
    .into_iter()
    .flatten()
    .find(|p| p.is_file())
}

/// The `--settings` hook that sends Claude's Bash commands through `rtk`.
fn hook(rtk: &Path) -> Value {
    let program = rtk.to_string_lossy().replace('\\', "/");
    json!({"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":format!("\"{program}\" hook claude")}]}]}})
}

/// Adds RTK to a Claude Code invocation when the turn runs in Autopilot and the setting is on.
/// Returns whether it did. A missing binary leaves the turn unchanged.
pub fn apply(
    data: &Path,
    access: AccessMode,
    command: &mut tokio::process::Command,
    args: &mut Vec<String>,
) -> bool {
    if access != AccessMode::Autopilot || !crate::settings::AppSettings::load(data).compact_shell {
        return false;
    }
    let Some(rtk) = executable() else {
        return false;
    };
    add(data, &rtk, command, args);
    true
}

fn add(data: &Path, rtk: &Path, command: &mut tokio::process::Command, args: &mut Vec<String>) {
    let hooks = hook(rtk);
    // Claude takes one `--settings`: merge into one already there.
    if let Some(i) = args.iter().position(|a| a == "--settings") {
        if let Ok(mut settings) = serde_json::from_str::<Value>(&args[i + 1]) {
            let list = settings["hooks"]["PreToolUse"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let mut merged = list;
            merged.extend(
                hooks["hooks"]["PreToolUse"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default(),
            );
            settings["hooks"]["PreToolUse"] = Value::Array(merged);
            args[i + 1] = settings.to_string();
        }
    } else {
        args.extend(["--settings".into(), hooks.to_string()]);
    }
    // The rewrite is a bare `rtk …`: the agent's shell finds this copy first.
    if let Some(dir) = rtk.parent() {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut dirs = vec![dir.to_path_buf()];
        dirs.extend(std::env::split_paths(&path));
        if let Ok(joined) = std::env::join_paths(dirs) {
            command.env("PATH", joined);
        }
    }
    command
        .env("RTK_DB_PATH", data.join("rtk").join("history.db"))
        .env("RTK_TELEMETRY_DISABLED", "1");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of(command: &tokio::process::Command, key: &str) -> Option<String> {
        command
            .as_std()
            .get_envs()
            .find(|(k, _)| *k == key)
            .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    #[test]
    fn autopilot_gets_the_hook_path_and_private_history() {
        let data = crate::test_support::TempDir::new("lumen-compact-shell");
        let rtk = data.join("bin").join("rtk.exe");
        let mut command = tokio::process::Command::new("claude");
        let mut args = vec!["--print".to_string()];
        add(&data, &rtk, &mut command, &mut args);
        let i = args.iter().position(|a| a == "--settings").unwrap();
        let settings: Value = serde_json::from_str(&args[i + 1]).unwrap();
        let hook = &settings["hooks"]["PreToolUse"][0];
        assert_eq!(hook["matcher"], "Bash");
        let program = rtk.to_string_lossy().replace('\\', "/");
        assert_eq!(
            hook["hooks"][0]["command"],
            format!("\"{program}\" hook claude")
        );
        let path = env_of(&command, "PATH").unwrap();
        assert!(path.starts_with(&*rtk.parent().unwrap().to_string_lossy()));
        assert_eq!(
            env_of(&command, "RTK_DB_PATH").unwrap(),
            data.join("rtk").join("history.db").to_string_lossy()
        );
        assert_eq!(
            env_of(&command, "RTK_TELEMETRY_DISABLED").as_deref(),
            Some("1")
        );
    }

    #[test]
    fn an_existing_settings_argument_keeps_its_hooks() {
        let data = crate::test_support::TempDir::new("lumen-compact-shell");
        let rtk = data.join("rtk");
        let mut command = tokio::process::Command::new("claude");
        let existing = json!({"permissions":{"deny":["x"]},"hooks":{"PreToolUse":[{"matcher":"Edit","hooks":[]}]}});
        let mut args = vec!["--settings".to_string(), existing.to_string()];
        add(&data, &rtk, &mut command, &mut args);
        assert_eq!(args.iter().filter(|a| *a == "--settings").count(), 1);
        let settings: Value = serde_json::from_str(&args[1]).unwrap();
        assert_eq!(settings["permissions"]["deny"][0], "x");
        let hooks = settings["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(hooks.len(), 2);
        assert_eq!(hooks[0]["matcher"], "Edit");
        assert_eq!(hooks[1]["matcher"], "Bash");
    }

    #[test]
    fn only_autopilot_with_the_setting_on() {
        let data = crate::test_support::TempDir::new("lumen-compact-shell");
        for access in [AccessMode::ReadOnly, AccessMode::FileEdits, AccessMode::Ask] {
            let mut command = tokio::process::Command::new("claude");
            let mut args = vec![];
            assert!(!apply(&data, access, &mut command, &mut args));
            assert!(args.is_empty());
        }
        std::fs::write(data.join("settings.json"), r#"{"compactShell":false}"#).unwrap();
        let mut command = tokio::process::Command::new("claude");
        let mut args = vec![];
        assert!(!apply(
            &data,
            AccessMode::Autopilot,
            &mut command,
            &mut args
        ));
        assert!(args.is_empty());
    }
}
