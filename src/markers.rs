//! The lines the runner logs for jobs and steps (status, step output,
//! annotations), and their parsing: `history` rebuilds jobs and steps from
//! them for the dashboard.

const JOB_START: &str = "🚀 start job on ";
const JOB_SKIPPED: &str = "⏭️  job skipped";
const STEP_START: &str = "⭐ ";
const NOTE: &str = "ℹ️  ";
const STEP_SKIPPED: &str = "⏭️  ";
/// Prefixes of a step's end line, by its status.
const STEP_ENDS: [(&str, &str); 4] = [
    ("  ✅ ", "success"),
    ("  ❌ ", "failure"),
    ("  🛑 ", "cancelled"),
    ("  ⚠️  ", "warning"),
];

/// `🚀 start job on <backend>`.
pub fn job_start(backend: &str) -> String {
    format!("{JOB_START}{backend}")
}

pub fn parse_job_start(msg: &str) -> Option<&str> {
    msg.strip_prefix(JOB_START)
}

/// `🏁 job success in 1.2s`, or `❌ job <result> in 1.2s`.
pub fn job_end(result: &str, secs: f64) -> String {
    let icon = if result == "success" { "🏁" } else { "❌" };
    format!("{icon} job {result} in {secs:.1}s")
}

/// The result and seconds of a `job_end` line.
pub fn parse_job_end(msg: &str) -> Option<(&str, Option<f64>)> {
    let rest = msg
        .strip_prefix("🏁 job ")
        .or_else(|| msg.strip_prefix("❌ job "))?;
    let (result, secs) = rest.split_once(" in ")?;
    Some((result, secs.strip_suffix('s').and_then(|s| s.parse().ok())))
}

/// `⏭️  job skipped<why>`, where `why` starts with `: ` or ` (`.
pub fn job_skipped(why: &str) -> String {
    format!("{JOB_SKIPPED}{why}")
}

pub fn parse_job_skipped(msg: &str) -> Option<&str> {
    msg.strip_prefix(JOB_SKIPPED)
}

/// `⭐ <name>`: a step, or a pre or post hook, starts.
pub fn step_start(name: &str) -> String {
    format!("{STEP_START}{name}")
}

pub fn parse_step_start(msg: &str) -> Option<&str> {
    msg.strip_prefix(STEP_START)
}

/// `ℹ️  <text>`: something this job uses that a local run does not reproduce.
pub fn note(text: &str) -> String {
    format!("{NOTE}{text}")
}

pub fn parse_note(msg: &str) -> Option<&str> {
    msg.strip_prefix(NOTE)
}

/// `⏭️  <name>`: a step was skipped.
pub fn step_skipped(name: &str) -> String {
    format!("{STEP_SKIPPED}{name}")
}

pub fn parse_step_skipped(msg: &str) -> Option<&str> {
    msg.strip_prefix(STEP_SKIPPED)
}

/// How a step ended: ✅, 🛑 cancelled, ⚠️ failed but continuing (a failure
/// concluded as success by `continue-on-error`) or ❌, with its seconds if known.
pub fn step_end(name: &str, outcome: &str, conclusion: &str, secs: Option<f64>) -> String {
    let took = secs.map(|s| format!(" ({s:.1}s)")).unwrap_or_default();
    match (outcome, conclusion) {
        ("success", _) => format!("  ✅ {name}{took}"),
        ("cancelled", _) => format!("  🛑 {name} cancelled{took}"),
        (_, "success") => format!("  ⚠️  {name} failed, continuing{took}"),
        _ => format!("  ❌ {name}{took}"),
    }
}

/// The name, status (`success`, `failure`, `cancelled` or `warning`) and
/// seconds of a `step_end` line.
pub fn parse_step_end(msg: &str) -> Option<(&str, &'static str, Option<f64>)> {
    let (rest, status) = STEP_ENDS
        .iter()
        .find_map(|(p, st)| msg.strip_prefix(p).map(|rest| (rest, *st)))?;
    let (name, secs) = split_secs(rest);
    // The suffix tells these apart from annotations, which share the icon.
    let name = match status {
        "warning" => name.strip_suffix(" failed, continuing")?,
        "cancelled" => name.strip_suffix(" cancelled")?,
        _ => name,
    };
    Some((name, status, secs))
}

/// `  | <line>`: a line a step printed.
pub fn output(line: &str) -> String {
    format!("  | {line}")
}

pub fn parse_output(msg: &str) -> Option<&str> {
    msg.strip_prefix("  | ")
}

/// `  ❗ <text>` (`error`), `  ⚠️  <text>` (`warning`) or `  ℹ️  <text>` (any
/// other level): a workflow command's or problem matcher's annotation, or a
/// runner message about the step.
pub fn annotation(level: &str, text: &str) -> String {
    let icon = match level {
        "error" => "❗",
        "warning" => "⚠️ ",
        _ => "ℹ️ ",
    };
    format!("  {icon} {text}")
}

/// The text of an `error` `annotation`.
pub fn parse_error_annotation(msg: &str) -> Option<&str> {
    msg.strip_prefix("  ❗ ")
}

/// `❌ post step failed (exit <code>)`: the newest running post step failed.
pub fn post_step_failed(code: i32) -> String {
    format!("❌ post step failed (exit {code})")
}

pub fn is_post_step_failed(msg: &str) -> bool {
    msg.starts_with("❌ post step failed")
}

/// The line that closes a run: workflows and jobs by result, the wall time and,
/// when the run was recorded, where the dashboard shows it. `🏁` when the run
/// succeeds (`ok`, as its exit code says), else `❌`. Not a job line: `history`
/// never sees it.
pub fn curtain(
    ok: bool,
    workflows: usize,
    results: &[&str],
    secs: f64,
    url: Option<&str>,
) -> String {
    let plural = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    let counts: Vec<String> = [
        ("success", "succeeded"),
        ("failure", "failed"),
        ("cancelled", "cancelled"),
        ("skipped", "skipped"),
    ]
    .iter()
    .filter_map(|(result, label)| {
        let n = results.iter().filter(|r| *r == result).count();
        (n > 0).then(|| format!("{n} {label}"))
    })
    .collect();
    let mut line = format!(
        "{} {}, {}",
        if ok { "🏁" } else { "❌" },
        plural(workflows, "workflow"),
        plural(results.len(), "job")
    );
    if !counts.is_empty() {
        line.push_str(&format!(": {}", counts.join(", ")));
    }
    line.push_str(&format!(" in {secs:.1}s"));
    if let Some(url) = url {
        line.push_str(&format!(" · {url}"));
    }
    line
}

/// What changed since the previous `--watch` run: each job (`wf / job`) whose
/// result changed, or that nothing did and how long the two runs took.
pub fn since_last(changed: &[(String, &str, &str)], secs: f64, last_secs: f64) -> String {
    if changed.is_empty() {
        return format!("🔁 no change since the last run ({secs:.1}s, was {last_secs:.1}s)");
    }
    let changes: Vec<String> = changed
        .iter()
        .map(|(job, before, after)| format!("{job}: {before} → {after}"))
        .collect();
    format!("🔁 since the last run: {}", changes.join("; "))
}

/// `name (1.2s)` → (`name`, 1.2); `name` → (`name`, None).
fn split_secs(s: &str) -> (&str, Option<f64>) {
    if let Some(rest) = s.strip_suffix("s)") {
        if let Some((name, secs)) = rest.rsplit_once(" (") {
            if let Ok(v) = secs.parse::<f64>() {
                return (name, Some(v));
            }
        }
    }
    (s, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_ends_parse_back() {
        for (outcome, conclusion, status) in [
            ("success", "success", "success"),
            ("failure", "failure", "failure"),
            ("cancelled", "cancelled", "cancelled"),
            ("failure", "success", "warning"),
        ] {
            let line = step_end("Run make (x)", outcome, conclusion, Some(1.25));
            assert_eq!(
                parse_step_end(&line),
                Some(("Run make (x)", status, Some(1.2))),
                "{line}"
            );
            let line = step_end("Wait for a", outcome, conclusion, None);
            assert_eq!(parse_step_end(&line), Some(("Wait for a", status, None)));
        }
    }

    #[test]
    fn step_lines_parse_back_and_annotations_are_no_step_ends() {
        assert_eq!(parse_output(&output("| x")), Some("| x"));
        assert_eq!(
            parse_error_annotation(&annotation("error", "boom")),
            Some("boom")
        );
        assert_eq!(parse_error_annotation(&annotation("warning", "w")), None);
        assert!(is_post_step_failed(&post_step_failed(2)));
        // `::warning::lint` in a step named `lint` does not end it.
        for level in ["warning", "notice", "error"] {
            assert_eq!(parse_step_end(&annotation(level, "lint")), None, "{level}");
        }
    }

    #[test]
    fn job_lines_parse_back() {
        assert_eq!(
            parse_job_end(&job_end("success", 2.04)),
            Some(("success", Some(2.0)))
        );
        assert_eq!(
            parse_job_end(&job_end("failure", 0.0)),
            Some(("failure", Some(0.0)))
        );
        assert_eq!(parse_job_start(&job_start("host")), Some("host"));
        assert_eq!(parse_job_skipped(&job_skipped(": why")), Some(": why"));
        assert_eq!(parse_step_start(&step_start("Run a")), Some("Run a"));
        assert_eq!(parse_step_skipped(&step_skipped("Run a")), Some("Run a"));
        assert_eq!(parse_note(&note("x is not y")), Some("x is not y"));
    }

    #[test]
    fn curtain_counts_jobs_by_result() {
        assert_eq!(
            curtain(true, 1, &["success"], 2.04, None),
            "🏁 1 workflow, 1 job: 1 succeeded in 2.0s"
        );
        assert_eq!(
            curtain(
                false,
                2,
                &["success", "failure", "skipped", "success"],
                12.25,
                Some("http://127.0.0.1:7766/#/run/1-2")
            ),
            "❌ 2 workflows, 4 jobs: 2 succeeded, 1 failed, 1 skipped in 12.2s · http://127.0.0.1:7766/#/run/1-2"
        );
        // A workflow that failed to load fails the run, whatever its jobs did.
        assert!(curtain(false, 1, &["success"], 1.0, None).starts_with("❌ "));
        assert_eq!(
            curtain(true, 0, &[], 0.0, None),
            "🏁 0 workflows, 0 jobs in 0.0s"
        );
        // Never mistaken for a job's end line by the dashboard.
        assert_eq!(
            parse_job_end(&curtain(true, 1, &["success"], 1.0, None)),
            None
        );
    }

    #[test]
    fn since_last_names_changed_jobs() {
        assert_eq!(
            since_last(&[], 3.0, 4.25),
            "🔁 no change since the last run (3.0s, was 4.2s)"
        );
        assert_eq!(
            since_last(
                &[
                    ("ci / test".into(), "failure", "success"),
                    ("ci / lint".into(), "success", "failure")
                ],
                1.0,
                1.0
            ),
            "🔁 since the last run: ci / test: failure → success; ci / lint: success → failure"
        );
    }
}
