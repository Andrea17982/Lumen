//! Filters long, successful output of reporting commands. The command itself is never changed:
//! this only decides what the model reads. Failure output stays intact; the original is saved
//! in `.lumen/spill` by the caller.
use std::collections::HashSet;

pub struct Filtered {
    pub text: String,
    pub lines_before: usize,
    pub lines_after: usize,
}

/// A command with shell syntax, a machine format or a non-allowlisted program is returned
/// unchanged. Conservative by design: a false negative only costs noise, a false positive
/// could hide a signal.
pub fn filter(command: &str, stdout: &str, stderr: &str, success: bool) -> Option<Filtered> {
    if !success || !allowlisted(command) {
        return None;
    }
    let combined = if stderr.trim().is_empty() {
        stdout.to_owned()
    } else if stdout.trim().is_empty() {
        stderr.to_owned()
    } else {
        format!("{stdout}\n{stderr}")
    };
    let lines: Vec<&str> = combined.lines().collect();
    if lines.len() < 400 {
        return None;
    }
    let mut keep = vec![false; lines.len()];
    for (i, line) in lines.iter().enumerate() {
        if crate::context::is_signal(line) {
            let end = (i + 40).min(lines.len());
            keep[i.saturating_sub(2)..end].fill(true);
        }
    }
    for line in keep.iter_mut().take(5) {
        *line = true;
    }
    for line in keep.iter_mut().skip(lines.len().saturating_sub(15)) {
        *line = true;
    }
    let mut out = vec![];
    let mut seen = HashSet::new();
    for (i, line) in lines.iter().enumerate() {
        if keep[i] && (crate::context::is_signal(line) || seen.insert(*line)) {
            out.push(*line);
        }
    }
    if out.len() >= lines.len() {
        return None;
    }
    Some(Filtered {
        text: out.join("\n"),
        lines_before: lines.len(),
        lines_after: out.len(),
    })
}

fn allowlisted(command: &str) -> bool {
    let command = command.trim();
    if command.is_empty() || command.chars().any(|c| "|&;<>`$\"'(){}%!^\n\r".contains(c)) {
        return false;
    }
    let words: Vec<&str> = command.split_whitespace().collect();
    let Some(program) = words.first().copied() else {
        return false;
    };
    if [
        "--porcelain",
        "--json",
        "-z",
        "--format",
        "--output",
        "--message-format",
    ]
    .iter()
    .any(|flag| words.contains(flag))
    {
        return false;
    }
    match program {
        "git" => match words.get(1).copied() {
            Some("status" | "log" | "branch") => true,
            Some("diff") => words.contains(&"--stat"),
            _ => false,
        },
        "cargo" => matches!(
            words.get(1).copied(),
            Some("build" | "test" | "clippy" | "check")
        ),
        "npm" | "pnpm" | "yarn" => match words.get(1).copied() {
            Some("install" | "test") => true,
            Some("run") => matches!(words.get(2).copied(), Some("test" | "build")),
            _ => false,
        },
        "tsc" | "vitest" | "jest" | "pytest" => true,
        "dotnet" => matches!(words.get(1).copied(), Some("build" | "test")),
        "go" => matches!(words.get(1).copied(), Some("build" | "test")),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(signals: &[&str]) -> String {
        let mut text = String::new();
        for i in 0..5000 {
            text.push_str(&format!("   Compiling crate{i} v1.0\n"));
        }
        for signal in signals {
            text.push_str(signal);
            text.push('\n');
            for i in 0..8 {
                text.push_str(&format!("  at frame {i}\n"));
            }
        }
        text
    }

    #[test]
    fn a_long_successful_build_is_smaller_and_keeps_every_signal() {
        let text = log(&[
            "error[E0308]: mismatched types",
            "warning: unused variable",
            "test result: FAILED. 1 passed; 1 failed",
        ]);
        let filtered = filter("cargo test", &text, "", true).expect("filtered");
        assert!(filtered.lines_after < filtered.lines_before / 10);
        for signal in ["E0308", "warning: unused", "test result: FAILED"] {
            assert!(filtered.text.contains(signal), "missing {signal}");
        }
    }

    #[test]
    fn failure_non_allowlisted_machine_formats_and_shell_syntax_are_untouched() {
        let text = log(&["error: boom"]);
        assert!(filter("cargo test", &text, "", false).is_none());
        assert!(filter("echo hello", &text, "", true).is_none());
        assert!(filter("git status --porcelain", &text, "", true).is_none());
        assert!(filter("cargo test && echo done", &text, "", true).is_none());
        assert!(filter("cargo test | head", &text, "", true).is_none());
        assert!(filter("cargo test --output foo", &text, "", true).is_none());
    }

    #[test]
    fn a_signal_free_short_log_is_not_filtered() {
        let text = "   Compiling x\n".repeat(20);
        assert!(filter("cargo build", &text, "", true).is_none());
    }
}
