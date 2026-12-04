#!/usr/bin/env python3
"""Measure how fast runthrough passes on a step's output.

    scripts/bench_output.py [-r RUNS] [-n LINES] BINARY [BINARY ...]

Each scenario runs a `--host` job whose step prints LINES lines (awk, ~90
bytes each) in a throwaway git repository, with runthrough's stdout read
through a pipe as a terminal or `| tee` would. Binaries are run interleaved
(A B A B ...) after one warm-up each, so drift in the machine affects them
alike; each scenario gets a fresh XDG_CACHE_HOME, shared by its warm-ups and
runs (history on, as by default). Reported: median, min and max wall time, median CPU time (user+sys)
and the largest max RSS of the runthrough process, plus the lines it printed
(the same for every binary, or the comparison is not of the same work).

Scenarios:
  1job        one job, LINES lines
  1job-nohist the same with --no-history
  4jobs       four matrix legs in parallel, LINES/4 lines each
  1job-20sec  one job, LINES lines, 20 secrets registered (none in the output)
"""
import argparse
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

STEP = """name: out
on: push
jobs:
  out:
    runs-on: ubuntu-latest
{matrix}    steps:
      - run: |
          awk -v n="$N" 'BEGIN {{ for (i = 1; i <= n; i++) printf "test module::case_%d ... ok (%d ms) some typical output text here\\n", i, i % 97 }}'
        env:
          N: ${{{{ vars.N }}}}
"""
MATRIX = """    strategy:
      matrix:
        leg: [1, 2, 3, 4]
"""


def repo(root, name, matrix):
    d = os.path.join(root, name)
    os.makedirs(os.path.join(d, ".github/workflows"))
    with open(os.path.join(d, ".github/workflows/out.yml"), "w") as f:
        f.write(STEP.format(matrix=MATRIX if matrix else ""))
    git = ["git", "-C", d, "-c", "user.name=b", "-c", "user.email=b@b"]
    subprocess.run(git + ["init", "-q"], check=True)
    subprocess.run(git + ["add", "-A"], check=True)
    subprocess.run(git + ["commit", "-qm", "init"], check=True)
    return d


def run(binary, cwd, args, env):
    start = time.perf_counter()
    p = subprocess.Popen([binary] + args, cwd=cwd, env=env,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    lines = 0
    for chunk in iter(lambda: p.stdout.read(1 << 16), b""):
        lines += chunk.count(b"\n")
    _, status, usage = os.wait4(p.pid, 0)
    wall = time.perf_counter() - start
    if os.waitstatus_to_exitcode(status) != 0:
        sys.exit(f"{binary} {args} exited with {status}")
    return wall, usage.ru_utime + usage.ru_stime, usage.ru_maxrss, lines


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("-r", "--runs", type=int, default=5)
    ap.add_argument("-n", "--lines", type=int, default=500_000)
    ap.add_argument("binaries", nargs="+")
    a = ap.parse_args()
    root = tempfile.mkdtemp(prefix="rt-bench-")
    try:
        one, four = repo(root, "one", False), repo(root, "four", True)
        n = a.lines
        secrets = [x for i in range(20) for x in ("-s", f"SECRET_{i}=s3cr3t-value-{i:02d}-xyzzy")]
        scenarios = {
            "1job": (one, ["--host", "--var", f"N={n}"]),
            "1job-nohist": (one, ["--host", "--no-history", "--var", f"N={n}"]),
            "4jobs": (four, ["--host", "--var", f"N={n // 4}"]),
            "1job-20sec": (one, ["--host", "--var", f"N={n}"] + secrets),
        }
        for name, (cwd, args) in scenarios.items():
            cache = tempfile.mkdtemp(dir=root)
            env = dict(os.environ, XDG_CACHE_HOME=cache)
            results = {b: [] for b in a.binaries}
            for b in a.binaries:
                run(b, cwd, args, env)
            for _ in range(a.runs):
                for b in a.binaries:
                    results[b].append(run(b, cwd, args, env))
            shutil.rmtree(cache)
            for b, rs in results.items():
                walls = [r[0] for r in rs]
                print(f"{name:12s} {b}: lines={rs[0][3]} wall median {statistics.median(walls):.3f}s "
                      f"[{min(walls):.3f}-{max(walls):.3f}] cpu median {statistics.median(r[1] for r in rs):.3f}s "
                      f"maxrss {max(r[2] for r in rs) // 1024}MB", flush=True)
    finally:
        shutil.rmtree(root)


if __name__ == "__main__":
    main()
