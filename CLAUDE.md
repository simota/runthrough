# CLAUDE.md

`runthrough` runs a repository's GitHub Actions workflows locally, act-style (one Rust binary crate). A change is wrong when it makes a local run disagree with GitHub (which jobs run, expression results, exit code) or print a secret unmasked. Users' docs: `README.md`; operations: `RUNBOOK.md`; review criteria: `REVIEW.md`.

## Commands

```sh
make check                         # typecheck, fmt --check, clippy -D warnings, unit + e2e tests: run before calling work done
cargo test expr::                  # one module's unit tests
cargo test --test e2e <name>       # one e2e test
cargo run -- -C tests/fixtures/repo --host -n   # try the CLI on the fixture repo
```

Without network, pass `CARGO_FLAGS=--offline` (dependencies must already be fetched). Exit codes: `0` jobs succeeded or skipped, `1` a job failed, `2` runthrough itself failed.

## Tests

- `tests/e2e.rs` runs the binary with `--host --no-cache-server --no-history` against `tests/fixtures/repo` (needs `bash`, `node`, `git`; no Docker) and asserts on stdout, so changing a log line (`<wf> / <job>: <result>`, the closing `🏁`/`❌` line, `***` masking, the markers in `src/markers.rs`) means updating those assertions.
- New behavior: add a workflow to `tests/fixtures/repo/.github/workflows/` triggered by an event no other fixture uses (each has its own: `deployment`, `release`, `check_run`, …) and assert on its output in `tests/e2e.rs`, or test a one-off workflow. Helpers there, all through `bin()` (which adds `--no-history`): `runthrough(&args) -> (exit code, stdout)` on the fixture repo with `--host --no-cache-server`; `let repo = TempRepo::new(); repo.workflow("x.yml", yaml); repo.run(&["--host", "--no-cache-server", …])` returns stdout.
- Tests needing Docker, Apple `container` or local ports are `#[ignore]`d (see `RUNBOOK.md`).

## Where things are

Each `src/*.rs` starts with a `//!` summary. Pipeline: `main.rs` (clap `Cli`, whose `///` comments are the `--help` and man page text; flag names follow act, `docs/act-parity.md`) → `workflow.rs` (validate and load YAML; values that may hold `${{ }}` stay `serde_yaml::Value` until evaluated) → `filters.rs` (`on.<event>` filters) → `planner.rs` (stages by `needs`, matrix) → `runner.rs`.

- `runner.rs`: `run_workflow` → `run_jobs` (a stage's jobs on threads) → `run_job_matrix` → `run_job`, or `run_reusable` for `jobs.<id>.uses`. `JobRun` is one job (backend, env, scratch root); `JobRun::exec_with` is the only place step processes are spawned (env files, workflow commands, masking). Every output line goes through `Logger::line`, which masks it.
- Step env precedence: runner → workflow → job → CLI `--env` → `GITHUB_ENV` additions → step `env:`.
- `expr.rs` expressions (`Ctx` holds the contexts and the status-function flags); `context.rs` the `github` context from git and the event payload; `commands.rs` env files, `::commands::` and `Masks`; `matchers.rs` problem matchers; `actions.rs` `uses:` and the action cache; `backend.rs` host, `docker` and Apple `container`.
- `markers.rs` formats the job and step log lines that `history.rs` parses back into run records for `dashboard.rs`; `info.rs` serves `--graph`, `--man-page`, `--bug-report`, `--install-hook` and `--watch`'s fingerprint.
- `servers.rs` cache (v1 and v2) and artifact servers: details in its module docs and `docs/specs/cache-v2.md`.
