# CLAUDE.md

`runthrough` runs a repository's GitHub Actions workflows locally, act-style (one Rust binary crate). A change is wrong when it makes a local run disagree with GitHub (which jobs run, expression results, exit code) or print a secret unmasked. Users' docs: `README.md`; operations: `RUNBOOK.md`; review criteria: `REVIEW.md`.

## Commands

```sh
make check                         # fmt, typecheck, clippy -D warnings, unit + e2e tests: run before calling work done
cargo test expr::                  # one module's unit tests
cargo test --test e2e <name>       # one e2e test
cargo run -- -C tests/fixtures/repo --host -n   # try the CLI on the fixture repo
```

Without network, pass `CARGO_FLAGS=--offline` (dependencies must already be fetched). Exit codes: `0` jobs succeeded or skipped, `1` a job failed, `2` runthrough itself failed.

## Code and tests

Each `src/*.rs` starts with a `//!` summary; the pipeline is `main.rs` → `workflow.rs` → `filters.rs` → `planner.rs` → `runner.rs`. `tests/e2e.rs` runs the binary on `tests/fixtures/repo` and asserts on stdout; its helpers (`runthrough`, `TempRepo`) are at its top.
