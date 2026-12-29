//! The agent harness: `scripts/check` and the `scripts/check-gate` hooks, run in a
//! scratch repository with a fake `cargo` whose results each test sets.

use std::path::Path;
use std::process::Command;

const FAKE_CARGO: &str = r#"#!/usr/bin/env bash
# fetch/check/clippy pass; fmt --check fails while UNFORMATTED exists and
# `fmt` removes it; test fails when FAIL_TEST exists.
case "$1" in
fmt)
    if [ "${2:-}" = --check ]; then
        [ -e UNFORMATTED ] && { echo "Diff in $PWD/src/lib.rs:1:"; exit 1; }
        exit 0
    fi
    rm -f UNFORMATTED ;;
test)
    if [ -e FAIL_TEST ]; then
        printf -- '---- it_works stdout ----\nassertion failed: "quoted"\tand tabbed\n\nfailures:\ntest result: FAILED. 0 passed; 1 failed; 0 ignored\n'
        exit 101
    fi
    echo "test result: ok. 1 passed; 0 failed; 0 ignored" ;;
esac
exit 0
"#;

struct Repo(tempfile::TempDir);

impl Repo {
    fn new() -> Repo {
        let repo = Repo(tempfile::tempdir().unwrap());
        // At run time, so a checkout moved with its target dir tests its own scripts.
        let root = std::env::var("CARGO_MANIFEST_DIR")
            .unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").into());
        let root = Path::new(&root);
        std::fs::create_dir_all(repo.path().join("scripts")).unwrap();
        for s in ["check", "check-gate", "tree-hash"] {
            std::fs::copy(
                root.join("scripts").join(s),
                repo.path().join("scripts").join(s),
            )
            .unwrap();
        }
        std::fs::write(repo.path().join(".gitignore"), "/target\n/cargo\n").unwrap();
        repo.write("cargo", FAKE_CARGO);
        Command::new("chmod")
            .arg("+x")
            .arg(repo.path().join("cargo"))
            .status()
            .unwrap();
        repo.write("src.txt", "v0");
        repo.git(&["init", "--quiet"]);
        repo.git(&["add", "-A"]);
        repo.git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "init",
        ]);
        repo
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.path().join(name), text).unwrap();
    }

    fn git(&self, args: &[&str]) {
        assert!(Command::new("git")
            .arg("-C")
            .arg(self.path())
            .args(args)
            .status()
            .unwrap()
            .success());
    }

    /// Run `scripts/<script> <args>` with the fake cargo: (exit code, stdout).
    fn run(&self, script: &str, args: &[&str]) -> (i32, String) {
        let out = Command::new(self.path().join("scripts").join(script))
            .args(args)
            .current_dir(self.path())
            .env("CARGO", self.path().join("cargo"))
            .env_remove("CARGO_FLAGS")
            .env_remove("CHECK_FMT")
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    }

    fn stop(&self) -> String {
        let out = Command::new(self.path().join("scripts/check-gate"))
            .arg("stop")
            .current_dir(self.path())
            .env("CARGO", self.path().join("cargo"))
            .env_remove("CARGO_FLAGS")
            .env_remove("CHECK_FMT")
            .output()
            .unwrap();
        // Hook stderr reaches the agent too: it must stay empty.
        assert_eq!(String::from_utf8_lossy(&out.stderr), "");
        assert_eq!(out.status.code(), Some(0));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}

#[test]
fn gate_ignores_a_turn_that_changed_nothing() {
    let repo = Repo::new();
    repo.run("check-gate", &["start"]);
    assert_eq!(repo.stop(), "");
    assert!(!repo.path().join("target/check/stamp").exists());
}

#[test]
fn gate_runs_the_check_itself_and_lets_a_passing_change_end() {
    let repo = Repo::new();
    repo.run("check-gate", &["start"]);
    repo.write("src.txt", "v1");
    assert_eq!(repo.stop(), "");
    let stamp = std::fs::read_to_string(repo.path().join("target/check/stamp")).unwrap();
    assert!(stamp.contains(" pass "), "{stamp}");
}

#[test]
fn gate_blocks_a_failing_change_once_with_the_failure() {
    let repo = Repo::new();
    repo.run("check-gate", &["start"]);
    repo.write("FAIL_TEST", "");
    let out = repo.stop();
    let block: serde_json::Value = serde_json::from_str(out.trim()).expect(&out);
    assert_eq!(block["decision"], "block");
    let reason = block["reason"].as_str().unwrap();
    assert!(reason.contains("--- it_works"), "{reason}");
    assert!(reason.contains("\"quoted\"\tand tabbed"), "{reason}");
    assert!(reason.contains("test result: FAILED"), "{reason}");
    // Repeating the stop on the same files would not change the result.
    assert_eq!(repo.stop(), "");
}

#[test]
fn gate_stops_blocking_after_four_failures_in_a_session() {
    let repo = Repo::new();
    repo.run("check-gate", &["start"]);
    repo.write("FAIL_TEST", "");
    for n in 0..4 {
        repo.write("src.txt", &format!("try {n}"));
        assert!(repo.stop().contains("\"block\""), "try {n}");
    }
    repo.write("src.txt", "try 4");
    assert_eq!(repo.stop(), "");
}

#[test]
fn check_applies_formatting_and_stamps_the_formatted_files() {
    let repo = Repo::new();
    repo.write("UNFORMATTED", "");
    let (code, out) = repo.run("check", &[]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("ok   fmt (reformatted: src/lib.rs)"), "{out}");
    assert!(!repo.path().join("UNFORMATTED").exists());
    // The stamp names the files as formatted, so the gate accepts them.
    repo.run("check-gate", &["start"]);
    repo.write("src.txt", "v1");
    repo.run("check", &[]);
    assert_eq!(repo.stop(), "");

    repo.write("UNFORMATTED", "");
    let out = Command::new(repo.path().join("scripts/check"))
        .current_dir(repo.path())
        .env("CARGO", repo.path().join("cargo"))
        .env("CHECK_FMT", "check")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("FAILED fmt"));
}

/// The hash comes from the files' contents, never from git's index, whose stat
/// data can call a file rewritten in the same second (or marked
/// assume-unchanged) unchanged; a stale hash would let an old pass stamp vouch
/// for new content.
#[test]
fn tree_hash_reads_contents_not_the_index() {
    let repo = Repo::new();
    let hash = || repo.run("tree-hash", &[]).1;
    let before = hash();
    repo.git(&["update-index", "--assume-unchanged", "src.txt"]);
    repo.write("src.txt", "v9");
    assert_ne!(hash(), before);
}
