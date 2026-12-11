//! Compact shell output for Claude Code in Autopilot, with the bundled RTK OSS edition
//! (Apache-2.0, `resources/rtk/<target>/`). RTK's own `PreToolUse` hook rewrites a known command
//! (`cargo test`, `git status`, …) to `rtk <command>`, which runs it unchanged and prints a
//! compact view of its output; unknown commands pass through. Measured in Round 4 (Claude,
//! 3 repetitions, 9/9 correct in both arms): tool calls −15% (95% CI −27%…−2%), −20% on the
//! shell-heavy tasks. No effect on Codex or OpenCode, so only Claude uses it.
//!
//! Autopilot only: Read only and File edits run Claude with `--restricted`, without hooks, and
//! Ask first must show the user the command they approve, not a rewrite. The hook never returns
//! a permission decision, and RTK leaves a command alone when the account's deny rules match it.
//! No telemetry, no user RTK config; RTK's history, recall store, tee files and audit log stay
//! in Lumen's data folder.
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

/// The bundled RTK, if this platform has one. Only debug builds look in the source tree: a
/// release build must not run, or put first on PATH, a file at its build machine's path.
pub fn executable() -> Option<PathBuf> {
    let file = if cfg!(windows) { "rtk.exe" } else { "rtk" };
    let relative = PathBuf::from("resources/rtk").join(target()).join(file);
    let source = cfg!(debug_assertions).then(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(&relative)
    });
    [
        crate::browser::resource_root().map(|p| p.join(&relative)),
        source,
    ]
    .into_iter()
    .flatten()
    .find(|p| p.is_file())
    .map(|p| dunce::simplified(&p).to_path_buf())
}

/// The program path as one single-quoted shell word (Claude runs hooks through a shell, Git
/// Bash on Windows, where `$` and backticks still expand inside double quotes).
fn shell_word(program: &Path) -> Option<String> {
    let text = program.to_str()?.replace('\\', "/");
    Some(format!("'{}'", text.replace('\'', r"'\''")))
}

/// The `--settings` hook that sends Claude's Bash commands through `rtk`.
fn hook(rtk: &Path) -> Option<Value> {
    let program = shell_word(rtk)?;
    Some(
        json!({"matcher":"Bash","hooks":[{"type":"command","command":format!("{program} hook claude")}]}),
    )
}

/// Adds RTK to a Claude Code invocation when the turn runs in Autopilot and the setting is on.
/// Returns whether it did. Anything it cannot set up leaves the turn unchanged.
pub fn apply(
    data: &Path,
    access: AccessMode,
    command: &mut tokio::process::Command,
    args: &mut Vec<String>,
) -> bool {
    apply_with(data, access, executable(), command, args)
}

fn apply_with(
    data: &Path,
    access: AccessMode,
    rtk: Option<PathBuf>,
    command: &mut tokio::process::Command,
    args: &mut Vec<String>,
) -> bool {
    if access != AccessMode::Autopilot || !crate::settings::AppSettings::load(data).compact_shell {
        return false;
    }
    let Some(rtk) = rtk else {
        return false;
    };
    let added = add(data, &rtk, command, args);
    if !added {
        eprintln!("compact command output is off for this turn: RTK could not be set up");
    }
    added
}

/// `args` with the hook added to Claude's one `--settings` (merged into one already there), or
/// `None` when that existing value is not a settings object this can extend.
fn with_hook(args: &[String], hook: Value) -> Option<Vec<String>> {
    let mut args = args.to_vec();
    let Some(i) = args.iter().position(|a| a == "--settings") else {
        args.extend([
            "--settings".into(),
            json!({"hooks":{"PreToolUse":[hook]}}).to_string(),
        ]);
        return Some(args);
    };
    let mut settings = serde_json::from_str::<Value>(args.get(i + 1)?).ok()?;
    let hooks = settings
        .as_object_mut()?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()?;
    hooks
        .entry("PreToolUse")
        .or_insert_with(|| json!([]))
        .as_array_mut()?
        .push(hook);
    args[i + 1] = settings.to_string();
    Some(args)
}

fn add(
    data: &Path,
    rtk: &Path,
    command: &mut tokio::process::Command,
    args: &mut Vec<String>,
) -> bool {
    // The rewrite is a bare `rtk …`: the agent's shell must find this copy first.
    let Some(dir) = rtk.parent() else {
        return false;
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![dir.to_path_buf()];
    dirs.extend(std::env::split_paths(&path));
    let Ok(joined) = std::env::join_paths(dirs) else {
        return false;
    };
    let Some(merged) = hook(rtk).and_then(|h| with_hook(args, h)) else {
        return false;
    };
    *args = merged;
    let state = data.join("rtk");
    command
        .env("PATH", joined)
        .env("RTK_DB_PATH", state.join("history.db"))
        .env("RTK_RECALL_DB", state.join("recall.db"))
        .env("RTK_TEE_DIR", state.join("tee"))
        .env("RTK_AUDIT_DIR", state.join("audit"))
        .env("RTK_NO_TOML", "1")
        .env("RTK_TELEMETRY_DISABLED", "1");
    true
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

    fn settings_of(args: &[String]) -> Value {
        let i = args.iter().position(|a| a == "--settings").unwrap();
        serde_json::from_str(&args[i + 1]).unwrap()
    }

    #[test]
    fn autopilot_gets_the_hook_path_and_private_state() {
        let data = crate::test_support::TempDir::new("lumen-compact-shell");
        let rtk = data.join("bin").join("rtk.exe");
        let mut command = tokio::process::Command::new("claude");
        let mut args = vec!["--print".to_string()];
        assert!(add(&data, &rtk, &mut command, &mut args));
        let settings = settings_of(&args);
        let hook = &settings["hooks"]["PreToolUse"][0];
        assert_eq!(hook["matcher"], "Bash");
        let program = rtk.to_string_lossy().replace('\\', "/");
        assert_eq!(
            hook["hooks"][0]["command"],
            format!("'{program}' hook claude")
        );
        let path = env_of(&command, "PATH").unwrap();
        assert!(path.starts_with(&*rtk.parent().unwrap().to_string_lossy()));
        let state = data.join("rtk");
        for (key, file) in [
            ("RTK_DB_PATH", "history.db"),
            ("RTK_RECALL_DB", "recall.db"),
            ("RTK_TEE_DIR", "tee"),
            ("RTK_AUDIT_DIR", "audit"),
        ] {
            assert_eq!(
                env_of(&command, key).unwrap(),
                state.join(file).to_string_lossy()
            );
        }
        assert_eq!(env_of(&command, "RTK_NO_TOML").as_deref(), Some("1"));
        assert_eq!(
            env_of(&command, "RTK_TELEMETRY_DISABLED").as_deref(),
            Some("1")
        );
    }

    #[test]
    fn the_hook_path_is_one_shell_word() {
        let word = shell_word(Path::new(r"C:\Users\a$b `x`\it's\rtk.exe")).unwrap();
        assert_eq!(word, r"'C:/Users/a$b `x`/it'\''s/rtk.exe'");
    }

    #[test]
    fn an_existing_settings_argument_keeps_its_hooks() {
        let data = crate::test_support::TempDir::new("lumen-compact-shell");
        let rtk = data.join("rtk");
        let mut command = tokio::process::Command::new("claude");
        let existing = json!({"permissions":{"deny":["x"]},"hooks":{"PreToolUse":[{"matcher":"Edit","hooks":[]}]}});
        let mut args = vec!["--settings".to_string(), existing.to_string()];
        assert!(add(&data, &rtk, &mut command, &mut args));
        assert_eq!(args.iter().filter(|a| *a == "--settings").count(), 1);
        let settings = settings_of(&args);
        assert_eq!(settings["permissions"]["deny"][0], "x");
        let hooks = settings["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(hooks.len(), 2);
        assert_eq!(hooks[0]["matcher"], "Edit");
        assert_eq!(hooks[1]["matcher"], "Bash");
    }

    #[test]
    fn settings_it_cannot_extend_leave_the_turn_unchanged() {
        let data = crate::test_support::TempDir::new("lumen-compact-shell");
        let rtk = data.join("rtk");
        for existing in [
            vec!["--settings".to_string()],
            vec!["--settings".to_string(), "settings.json".to_string()],
            vec!["--settings".to_string(), r#"{"hooks":[]}"#.to_string()],
            vec![
                "--settings".to_string(),
                r#"{"hooks":{"PreToolUse":{}}}"#.to_string(),
            ],
            vec!["--settings".to_string(), "[]".to_string()],
        ] {
            let mut command = tokio::process::Command::new("claude");
            let mut args = existing.clone();
            assert!(!add(&data, &rtk, &mut command, &mut args));
            assert_eq!(args, existing);
            assert!(env_of(&command, "PATH").is_none());
        }
    }

    #[test]
    fn only_autopilot_with_the_setting_on_and_a_binary() {
        let data = crate::test_support::TempDir::new("lumen-compact-shell");
        let rtk = || Some(data.join("bin").join("rtk"));
        let run = |access, rtk: Option<PathBuf>| {
            let mut command = tokio::process::Command::new("claude");
            let mut args = vec![];
            let applied = apply_with(&data, access, rtk, &mut command, &mut args);
            assert_eq!(applied, !args.is_empty());
            assert_eq!(applied, env_of(&command, "PATH").is_some());
            applied
        };
        assert!(run(AccessMode::Autopilot, rtk()));
        assert!(!run(AccessMode::Autopilot, None));
        for access in [AccessMode::ReadOnly, AccessMode::FileEdits, AccessMode::Ask] {
            assert!(!run(access, rtk()));
        }
        std::fs::write(data.join("settings.json"), r#"{"compactShell":false}"#).unwrap();
        assert!(!run(AccessMode::Autopilot, rtk()));
    }
}
