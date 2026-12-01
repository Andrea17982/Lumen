//! Filters long, successful output of reporting commands. The command itself is never changed:
//! this only decides what the model reads. Failure output stays intact; the captured output is
//! saved in `.lumen/spill` by the caller.
use crate::context::is_signal;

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
    // A machine-readable success (JSON, a JSON line, or a structured logger) must never be
    // filtered: a Code Mode script may parse it.
    if lines.iter().take(20).any(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with('{')
            || trimmed.starts_with('[')
            || trimmed.starts_with('"')
            || line.contains("\"level\":")
    }) {
        return None;
    }
    let mut keep = vec![false; lines.len()];
    for (i, line) in lines.iter().enumerate() {
        if is_signal(line) {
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
    let mut out: Vec<&str> = vec![];
    let mut last_emitted: Option<usize> = None;
    let mut previous: Option<(usize, &str)> = None;
    for (i, line) in lines.iter().enumerate() {
        if !keep[i] {
            continue;
        }
        if let Some(last) = last_emitted {
            if i > last + 1 {
                out.push("…");
            }
        }
        // Collapse only adjacent duplicate lines. A warning repeated after another block
        // keeps its own header and following file location.
        if previous.is_some_and(|(at, text)| at + 1 == i && text == *line) {
            last_emitted = Some(i);
            continue;
        }
        out.push(*line);
        previous = Some((i, *line));
        last_emitted = Some(i);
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
    // Only plain tokens: no quoting, expansion, escapes, wildcards or shell operators.
    if command.is_empty()
        || !command
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " _./:=@+,-".contains(c))
    {
        return false;
    }
    let words: Vec<&str> = command.split_whitespace().collect();
    let Some(program) = words.first().copied() else {
        return false;
    };
    if words.iter().any(|word| machine_flag(word)) {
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

fn machine_flag(word: &str) -> bool {
    const FLAGS: [&str; 9] = [
        "--porcelain",
        "--json",
        "-json",
        "--format",
        "--message-format",
        "--output",
        "--reporter",
        "--logger",
        "--json-report",
    ];
    FLAGS.iter().any(|flag| {
        word == *flag
            || word
                .strip_prefix(flag)
                .is_some_and(|rest| rest.starts_with('='))
    })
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

    fn in_order(filtered: &str, original: &str) -> bool {
        let mut lines = original.lines();
        filtered.lines().all(|line| {
            if line == "…" {
                return true;
            }
            lines.any(|candidate| candidate == line)
        })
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
        assert!(in_order(&filtered.text, &text), "filter rewrote the order");
    }

    #[test]
    fn warnings_without_a_colon_and_repeated_headers_are_kept() {
        let mut text = log(&["C:\\a.cs(1,1): warning CS0168: unused variable"]);
        text.push_str("C:\\b.cs(2,2): warning CS0168: unused variable\n --> b.cs:2:2\n");
        let filtered = filter("dotnet build", &text, "", true).expect("filtered");
        assert_eq!(filtered.text.matches("warning CS0168").count(), 2);
        assert!(filtered.text.contains("--> b.cs:2:2"));
    }

    #[test]
    fn failure_machine_formats_json_and_shell_syntax_are_untouched() {
        let text = log(&["error: boom"]);
        assert!(filter("cargo test", &text, "", false).is_none());
        assert!(filter("echo hello", &text, "", true).is_none());
        assert!(filter("go test -json", &text, "", true).is_none());
        assert!(filter("cargo build --message-format=json", &text, "", true).is_none());
        assert!(filter("git status --porcelain=v2", &text, "", true).is_none());
        assert!(filter("vitest --reporter=json", &text, "", true).is_none());
        assert!(filter("cargo test && echo done", &text, "", true).is_none());
        assert!(filter("cargo test | head", &text, "", true).is_none());
        assert!(filter("cargo test --output foo", &text, "", true).is_none());
        assert!(filter("cargo test\ncargo build", &text, "", true).is_none());
        assert!(filter("cargo test > out.txt", &text, "", true).is_none());
    }

    #[test]
    fn json_output_is_not_filtered_even_for_an_allowlisted_command() {
        let mut text = String::from("{\"level\":\"info\",\"message\":\"start\"}\n");
        text.push_str(&"{\"level\":\"info\",\"message\":\"x\"}\n".repeat(500));
        assert!(filter("go test", &text, "", true).is_none());
    }

    #[test]
    fn short_and_signal_free_logs_are_not_misreported() {
        assert!(filter("cargo build", &"   Compiling x\n".repeat(399), "", true).is_none());
        let long = "   Compiling x\n".repeat(500);
        let filtered = filter("cargo build", &long, "", true).expect("filtered");
        assert!(filtered.lines_after < filtered.lines_before);
        assert!(in_order(&filtered.text, &long));
    }
}
