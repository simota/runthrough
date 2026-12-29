//! Keeps the Markdown docs pointing at things that exist: repository paths,
//! local links and `make` targets in every doc, and code identifiers in the
//! agent-facing ones (CLAUDE.md, REVIEW.md), which are read as instructions.

use regex::Regex;
use std::path::Path;

const DOCS: &[&str] = &[
    "CLAUDE.md",
    "REVIEW.md",
    "RUNBOOK.md",
    "README.md",
    "CHANGELOG.md",
    ".github/pull_request_template.md",
];
const AGENT_DOCS: &[&str] = &["CLAUDE.md", "REVIEW.md"];

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// All Rust and HTML sources, where a documented identifier must appear.
fn sources(root: &Path) -> String {
    let mut text = String::new();
    for dir in ["src", "tests"] {
        for entry in std::fs::read_dir(root.join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "rs" || e == "html") {
                text.push_str(&read(&path));
            }
        }
    }
    text
}

fn stale_references(root: &Path, doc: &str, sources: &str) -> Vec<String> {
    let text = read(&root.join(doc));
    let code = Regex::new(r"`([^`\n]+)`").unwrap();
    let path =
        Regex::new(r"(?:^|\s)((?:src|tests|scripts|docs|Formula|\.github)/[\w./-]*\w/?)").unwrap();
    let ident = Regex::new(
        r"^(?:[A-Za-z_]\w*(?:::[A-Za-z_]\w*)+|[a-z][a-z0-9]*(?:_[a-z0-9]+)+|[A-Z][a-z0-9]+(?:[A-Z][a-z0-9]*)+)$",
    )
    .unwrap();
    let make = Regex::new(r"\bmake ([a-z]+)").unwrap();
    let link = Regex::new(r"\]\(([^)#\s]+)(?:#[^)]*)?\)").unwrap();
    let makefile = read(&root.join("Makefile"));
    let fixture = root.join("tests/fixtures/repo");
    let mut stale = Vec::new();

    for span in code.captures_iter(&text) {
        let span = &span[1];
        for p in path.captures_iter(span) {
            let p = &p[1];
            if !p.contains('<') && !root.join(p).exists() && !fixture.join(p).exists() {
                stale.push(format!("path `{p}`"));
            }
        }
        // Go test names (act's suite) are not ours.
        if AGENT_DOCS.contains(&doc) && ident.is_match(span) && !span.starts_with("Test") {
            for segment in span.split("::") {
                let word = Regex::new(&format!(r"\b{}\b", regex::escape(segment))).unwrap();
                if !word.is_match(sources) {
                    stale.push(format!("identifier `{span}`"));
                }
            }
        }
    }
    for m in make.captures_iter(&text) {
        if !makefile
            .lines()
            .any(|l| l.starts_with(&format!("{}:", &m[1])))
        {
            stale.push(format!("make target `{}`", &m[1]));
        }
    }
    for l in link.captures_iter(&text) {
        let target = &l[1];
        if !target.contains("://") && !root.join(doc).parent().unwrap().join(target).exists() {
            stale.push(format!("link `{target}`"));
        }
    }
    stale
}

#[test]
fn docs_reference_what_exists() {
    // At run time, so a checkout moved with its target dir still checks itself.
    let root =
        std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").into());
    let root = Path::new(&root);
    let sources = sources(root);
    let stale: Vec<String> = DOCS
        .iter()
        .flat_map(|doc| {
            stale_references(root, doc, &sources)
                .into_iter()
                .map(move |s| format!("{doc}: {s}"))
        })
        .collect();
    assert!(
        stale.is_empty(),
        "docs name things that do not exist (rename or drop the reference):\n  {}",
        stale.join("\n  ")
    );
}

#[test]
fn the_checker_flags_stale_references() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("tests")).unwrap();
    std::fs::write(root.join("src/lib.rs"), "fn real_fn() {} struct JobRun;").unwrap();
    std::fs::write(root.join("Makefile"), "check: ## x\n").unwrap();
    std::fs::write(
        root.join("CLAUDE.md"),
        "`src/lib.rs` `real_fn` `JobRun::real_fn` `make check` `TestRunEvent`\n\
         `src/gone.rs` `gone_fn` `JobRun::gone` `make nope` [x](NOPE.md)\n",
    )
    .unwrap();
    let stale = stale_references(root, "CLAUDE.md", &sources(root));
    assert_eq!(
        stale,
        [
            "path `src/gone.rs`",
            "identifier `gone_fn`",
            "identifier `JobRun::gone`",
            "make target `nope`",
            "link `NOPE.md`",
        ]
    );
}

/// CLAUDE.md sends readers to each module's `//!` summary.
#[test]
fn every_source_file_starts_with_a_module_summary() {
    let root =
        std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").into());
    let missing: Vec<String> = std::fs::read_dir(Path::new(&root).join("src"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "rs"))
        .filter(|p| !read(p).starts_with("//!"))
        .map(|p| p.display().to_string())
        .collect();
    assert!(missing.is_empty(), "no `//!` summary: {missing:?}");
}

#[test]
fn unfinished_work_is_not_noted_in_the_tree() {
    let root =
        std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").into());
    let root = Path::new(&root);
    let note = Regex::new(r"\b(?:TOD[O]|FIXM[E]|HAC[K])\b").unwrap();
    let mut files: Vec<_> = DOCS.iter().map(|d| root.join(d)).collect();
    for dir in ["src", "tests", "scripts", ".github/workflows"] {
        let entries = std::fs::read_dir(root.join(dir)).unwrap();
        files.extend(entries.map(|e| e.unwrap().path()).filter(|p| p.is_file()));
    }
    let mut notes = Vec::new();
    for file in &files {
        for (n, line) in read(file).lines().enumerate() {
            if note.is_match(line) {
                notes.push(format!("{}:{}: {line}", file.display(), n + 1));
            }
        }
    }
    assert!(notes.is_empty(), "{}", notes.join("\n"));
}
