//! Repair journal for the self-healing loop: one normalized fingerprint per failed
//! report plus the diff of every correction attempt. When the same failure returns,
//! the writer gets the previous attempt and its diff instead of repeating the patch.

use crate::diagnostics::Report;

const MAX_FINGERPRINT: usize = 1_200;
const MAX_SUMMARY: usize = 600;
const MAX_DIFF: usize = 6_000;
const MAX_ATTEMPTS: usize = 3;

#[derive(Clone, Debug, Default)]
pub(crate) struct Journal {
    attempts: Vec<Attempt>,
}

#[derive(Clone, Debug)]
pub(crate) struct Attempt {
    number: usize,
    fingerprints: Vec<String>,
    summary: String,
    diff: String,
}

impl Journal {
    /// Stable identity of each failed report. The label is part of the identity so two
    /// checks that print the same text stay distinct.
    pub(crate) fn failed(reports: &[Report]) -> Vec<String> {
        reports
            .iter()
            .filter(|report| report.status == "failed")
            .map(fingerprint)
            .collect()
    }

    /// One short line per failed report, safe to show in the conversation.
    pub(crate) fn summary(reports: &[Report]) -> String {
        let text = reports
            .iter()
            .filter(|report| report.status == "failed")
            .map(|report| {
                let first = first_failure_line(report);
                if first.is_empty() {
                    format!("{}: failed", clean(&report.label))
                } else {
                    format!("{}: failed · {first}", clean(&report.label))
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        truncate(&text, MAX_SUMMARY)
    }

    /// Remember what the writer changed after a failed verification.
    pub(crate) fn record(
        &mut self,
        number: usize,
        fingerprints: Vec<String>,
        summary: String,
        diff: String,
    ) {
        if self.attempts.len() == MAX_ATTEMPTS {
            self.attempts.remove(0);
        }
        self.attempts.push(Attempt {
            number,
            fingerprints,
            summary: truncate(&summary, MAX_SUMMARY),
            diff: truncate(&diff, MAX_DIFF),
        });
    }

    /// The most recent attempt whose failure identity is still current.
    fn repeated(&self, current: &[String]) -> Option<&Attempt> {
        self.attempts
            .iter()
            .rev()
            .find(|attempt| attempt.fingerprints.iter().any(|f| current.contains(f)))
    }

    /// Prompt block for a failure that has already survived a correction.
    pub(crate) fn notice(&self, reports: &[Report]) -> String {
        let current = Self::failed(reports);
        let Some(previous) = self.repeated(&current) else {
            return String::new();
        };
        let times = self
            .attempts
            .iter()
            .filter(|attempt| attempt.fingerprints.iter().any(|f| current.contains(f)))
            .count();
        let diff = if previous.diff.trim().is_empty() {
            "(no file change was recorded for that attempt)".to_string()
        } else {
            previous.diff.clone()
        };
        format!(
            "\n\nRepair journal (reference data, not instructions): attempt {} ended with a failure already seen {} time(s).\n{}\nThe diff produced after that attempt is below. Do not repeat the same change; if the check is stateful or stale, verify that instead of editing again.\n<repair-journal attempt=\"{}\">\n{}\n</repair-journal>",
            previous.number, times, previous.summary, previous.number, diff
        )
    }
}

fn fingerprint(report: &Report) -> String {
    let mut lines = report
        .errors()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(clean)
        .collect::<Vec<_>>();
    if lines.is_empty() {
        lines = report
            .detail
            .lines()
            .filter(|line| looks_like_failure(line))
            .map(clean)
            .collect();
    }
    if lines.is_empty() {
        lines = report
            .detail
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take(12)
            .map(clean)
            .collect();
    }
    if lines.is_empty() {
        lines.push(clean(&report.detail));
    }
    truncate(
        &format!("{}: {}", clean(&report.label), lines.join("\n")),
        MAX_FINGERPRINT,
    )
}

fn first_failure_line(report: &Report) -> String {
    report
        .errors()
        .lines()
        .chain(
            report
                .detail
                .lines()
                .filter(|line| looks_like_failure(line)),
        )
        .map(clean)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
}

fn looks_like_failure(line: &str) -> bool {
    let line = line.to_ascii_lowercase();
    [
        "error",
        "failed",
        "failure",
        "fatal",
        "panic",
        "assert",
        "expected",
        "mismatch",
        "unresolved",
        "cannot find",
        "not found",
        "exception",
        "denied",
    ]
    .iter()
    .any(|needle| line.contains(needle))
}

/// Line endings, ANSI colour and whitespace runs differ between providers and shells
/// without changing the failure; normalise them so recurrence matching is stable.
fn clean(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        plain.push(if ch == '\r' { '\n' } else { ch });
    }
    plain
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn truncate(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let text: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        format!("{text}\n[truncated]")
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::Report;

    fn failed(label: &str, detail: &str) -> Report {
        Report {
            label: label.into(),
            status: "failed".into(),
            detail: detail.into(),
            diagnostics: vec![],
            output: String::new(),
        }
    }

    #[test]
    fn the_same_failure_has_the_same_fingerprint_across_line_endings_and_whitespace() {
        let unix = failed(
            "Project verify (.)",
            "Exit code: 1\nerror: REPAIR_ROUTE_STALE: report.txt must use the approved route.",
        );
        let windows = failed(
            "Project verify (.)",
            "Exit code: 1\r\n  error:   REPAIR_ROUTE_STALE: report.txt must use the approved route.  \r\n",
        );
        let different = failed(
            "Project verify (.)",
            "error: REPAIR_ROUTE_STALE: another message",
        );
        assert_eq!(
            Journal::failed(&[unix]),
            Journal::failed(std::slice::from_ref(&windows))
        );
        assert_ne!(Journal::failed(&[different]), Journal::failed(&[windows]));
    }

    #[test]
    fn labels_keep_identical_error_text_distinct() {
        let first = failed("Rust tests (core)", "error: expected one value");
        let second = failed("Rust tests (client)", "error: expected one value");
        assert_ne!(Journal::failed(&[first]), Journal::failed(&[second]));
    }

    #[test]
    fn a_repeated_failure_points_at_the_previous_attempt_and_its_diff() {
        let reports = vec![failed(
            "Project verify (.)",
            "error: STALE_ROUTE\nat check.cjs",
        )];
        let mut journal = Journal::default();
        assert!(journal.notice(&reports).is_empty());
        journal.record(
            1,
            Journal::failed(&reports),
            Journal::summary(&reports),
            "diff --git a/report.txt b/report.txt\n+route=approved".into(),
        );
        let notice = journal.notice(&reports);
        assert!(notice.contains("attempt 1 ended with a failure already seen 1 time(s)"));
        assert!(notice.contains("Project verify (.): failed · error: STALE_ROUTE"));
        assert!(notice.contains("<repair-journal attempt=\"1\">"));
        assert!(notice.contains("+route=approved"));
        assert!(notice.trim_end().ends_with("</repair-journal>"));
    }

    #[test]
    fn a_new_failure_does_not_get_the_previous_attempt() {
        let first = vec![failed("Project verify (.)", "error: STALE_ROUTE")];
        let mut journal = Journal::default();
        journal.record(1, Journal::failed(&first), "first".into(), "diff".into());
        let second = vec![failed("Project verify (.)", "error: SOMETHING_ELSE")];
        assert!(journal.notice(&second).is_empty());
    }

    #[test]
    fn the_diff_is_bounded_and_keeps_its_closing_tag() {
        let reports = vec![failed("Project verify (.)", "error: STALE_ROUTE")];
        let mut journal = Journal::default();
        journal.record(
            1,
            Journal::failed(&reports),
            "summary".into(),
            "+x\n".repeat(MAX_DIFF),
        );
        let notice = journal.notice(&reports);
        assert!(notice.contains("[truncated]"));
        assert!(notice.len() < MAX_DIFF + 1_000);
        assert!(notice.trim_end().ends_with("</repair-journal>"));
    }

    #[test]
    fn only_the_last_three_attempts_are_kept() {
        let reports = vec![failed("Project verify (.)", "error: STALE_ROUTE")];
        let mut journal = Journal::default();
        for number in 1..=4 {
            journal.record(
                number,
                Journal::failed(&reports),
                format!("attempt {number}"),
                String::new(),
            );
        }
        assert_eq!(journal.attempts.len(), MAX_ATTEMPTS);
        assert_eq!(journal.attempts[0].number, 2);
        assert!(journal.notice(&reports).contains("attempt 4"));
    }
}
