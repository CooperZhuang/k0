#!/usr/bin/env python3
"""Before/after VM microbenchmark for the 0.2 call-overhead optimization.

The baseline is the release binary built from the first public commit
(dae779f), before the optimization in b190f25. Run each binary on the same
eval source and compare wall-clock time (process start-up included).

    K0_BASE_BIN=/tmp/k0-before-opt python3 bench/perf_compare.py

`K0_NEW_BIN` overrides the new binary (default: target/release/k0). The script
writes bench/perf_results.json and checks that every output matches.
"""
from __future__ import annotations

import argparse
import json
import os
import pathlib
import platform
import statistics
import subprocess
import time

ROOT = pathlib.Path(__file__).resolve().parent

WORKLOADS = [
    ("fib25", "fib(n)=n<2?n:fib(n-1)+fib(n-2);fib(25)", 7),
    ("fib30", "fib(n)=n<2?n:fib(n-1)+fib(n-2);fib(30)", 3),
    ("tail_sum", "sum(n,a)=n==0?a:sum(n-1,a+n);sum(1000000,0)", 7),
    ("fold_closure", "fold(\\a,x.a+x,0,range(0,200000))", 7),
    (
        "map_filter",
        "len(filter(\\x.x%2==0,map(\\x.x*2,range(0,200000))))",
        7,
    ),
    (
        "call_loop",
        "step(f,x)=f(x);drive(n,f,x)=n==0?x:drive(n-1,f,f(x));drive(200000,\\x.x+1,0)",
        7,
    ),
]


def run_once(binary: str, source: str) -> tuple[float, bytes]:
    t0 = time.perf_counter()
    out = subprocess.run(
        [binary, "eval", source], stdout=subprocess.PIPE, stderr=subprocess.PIPE
    )
    ms = (time.perf_counter() - t0) * 1000
    if out.returncode != 0:
        raise SystemExit(
            f"{binary} failed ({out.returncode}): {out.stderr.decode(errors='replace')}"
        )
    return ms, out.stdout


def version(binary: str) -> str:
    out = subprocess.run([binary, "version"], stdout=subprocess.PIPE, text=True)
    return out.stdout.strip().replace("k0 ", "")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--base-bin", default=os.environ.get("K0_BASE_BIN"))
    ap.add_argument(
        "--new-bin",
        default=os.environ.get("K0_NEW_BIN")
        or str(ROOT.parent / "target/release/k0"),
    )
    args = ap.parse_args()
    if not args.base_bin:
        ap.error("--base-bin or K0_BASE_BIN is required")
    if not pathlib.Path(args.new_bin).exists():
        ap.error(f"new binary not found: {args.new_bin}")

    rows = []
    for name, source, runs in WORKLOADS:
        # One untimed warm-up for each binary, then alternate the order so
        # neither binary systematically gets the colder run.
        _, want = run_once(args.base_bin, source)
        _, got = run_once(args.new_bin, source)
        if want != got:
            raise SystemExit(f"{name}: outputs differ: {want!r} vs {got!r}")
        base_times: list[float] = []
        new_times: list[float] = []
        for i in range(runs):
            if i % 2 == 0:
                a, _ = run_once(args.base_bin, source)
                b, _ = run_once(args.new_bin, source)
            else:
                b, _ = run_once(args.new_bin, source)
                a, _ = run_once(args.base_bin, source)
            base_times.append(a)
            new_times.append(b)
        base_med = statistics.median(base_times)
        new_med = statistics.median(new_times)
        rows.append(
            {
                "name": name,
                "source": source,
                "runs": runs,
                "base_ms_median": round(base_med, 2),
                "new_ms_median": round(new_med, 2),
                "speedup": round(base_med / new_med, 2),
                "reduction_percent": round((1 - new_med / base_med) * 100, 1),
                "output": want.decode().strip(),
            }
        )
        print(
            f"{name:<13} base {base_med:8.2f} ms  new {new_med:8.2f} ms  "
            f"x{base_med / new_med:.2f}  -{(1 - new_med / base_med) * 100:.1f}%"
        )

    result = {
        "base_version": version(args.base_bin),
        "new_version": version(args.new_bin),
        "base_commit": "dae779f",
        "optimization_commit": "b190f25",
        "python": platform.python_version(),
        "platform": platform.platform(),
        "method": "wall-clock subprocess time for `k0 eval SOURCE`; stdout checked equal; alternating order; median of listed runs (warm-up excluded); process start-up included",
        "workloads": rows,
    }
    (ROOT / "perf_results.json").write_text(json.dumps(result, indent=2) + "\n")
    print(f"\nwrote {ROOT / 'perf_results.json'}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
