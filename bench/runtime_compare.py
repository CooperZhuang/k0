#!/usr/bin/env python3
"""Wall-clock comparison of the K0 VM and CPython on the benchmark tasks.

Process start-up is included. Times are medians of 7 runs; this is a rough
end-to-end comparison, not a microbenchmark. CPU-heavy tasks favour CPython;
K0's small native binary starts faster. K0 is not primarily a performance
engineering project.

    python3 bench/runtime_compare.py
"""

from __future__ import annotations

import json
import os
import pathlib
import shutil
import statistics
import subprocess
import sys
import time

ROOT = pathlib.Path(__file__).resolve().parent
TASKS = ROOT / "tasks"
K0 = os.environ.get("K0_BIN") or shutil.which("k0") or str(ROOT.parent / "target/release/k0")
RUNS = 7


def timed(cmd: list[str], inp: bytes) -> tuple[float, subprocess.CompletedProcess[bytes]]:
    t0 = time.perf_counter()
    out = subprocess.run(cmd, input=inp, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    return time.perf_counter() - t0, out


def main() -> int:
    stdin_path = ROOT / "wordcount.in"
    word_stdin = stdin_path.read_bytes() if stdin_path.exists() else b""
    rows = []
    for k0_path in sorted(TASKS.glob("*.k0")):
        py_path = k0_path.with_suffix(".py")
        data = word_stdin if "wordcount" in k0_path.name else b""
        k0_times: list[float] = []
        py_times: list[float] = []
        # Warm the file cache; outputs were checked by token_compare.py.
        timed([K0, "run", str(k0_path)], data)
        timed([sys.executable, str(py_path)], data)
        for _ in range(RUNS):
            a, ra = timed([K0, "run", str(k0_path)], data)
            b, rb = timed([sys.executable, str(py_path)], data)
            if ra.returncode != 0 or rb.returncode != 0:
                print(f"task failed: {k0_path.name}", file=sys.stderr)
                return 1
            k0_times.append(a)
            py_times.append(b)
        k0_med = statistics.median(k0_times) * 1000
        py_med = statistics.median(py_times) * 1000
        rows.append(
            {
                "name": k0_path.stem,
                "k0_ms_median": round(k0_med, 2),
                "cpython_ms_median": round(py_med, 2),
                "ratio_k0_over_cpython": round(k0_med / py_med, 2),
            }
        )
        print(f"{k0_path.stem:<18} K0 {k0_med:8.2f} ms   CPython {py_med:8.2f} ms   x{k0_med / py_med:.2f}")

    fib30 = (
        "fib(n)=n<2?n:fib(n-1)+fib(n-2);fib(30)",
        "def fib(n):\n    return n if n < 2 else fib(n - 1) + fib(n - 2)\nprint(fib(30))\n",
    )
    a = []
    b = []
    for i in range(3):
        ta, ra = timed([K0, "eval", fib30[0]], b"")
        tb, rb = timed([sys.executable, "-c", fib30[1]], b"")
        if ra.returncode != 0 or rb.returncode != 0:
            print("fib(30) failed", file=sys.stderr)
            return 1
        assert ra.stdout == rb.stdout == b"832040\n"
        a.append(ta * 1000)
        b.append(tb * 1000)
    fib_row = {
        "name": "fib(30) via eval/-c",
        "k0_ms_median": round(statistics.median(a), 2),
        "cpython_ms_median": round(statistics.median(b), 2),
        "ratio_k0_over_cpython": round(statistics.median(a) / statistics.median(b), 2),
    }
    print(f"{'fib(30)':<18} K0 {fib_row['k0_ms_median']:8.2f} ms   CPython {fib_row['cpython_ms_median']:8.2f} ms   x{fib_row['ratio_k0_over_cpython']:.2f}")
    k0_version = subprocess.run(
        [K0, "version"], stdout=subprocess.PIPE, text=True
    ).stdout.strip().replace("k0 ", "")
    result = {
        "k0_version": k0_version,
        "python": sys.version.split()[0],
        "method": f"wall clock around subprocess; median of {RUNS} runs for tasks, 3 for fib(30); stdout captured; process start-up included",
        "tasks": rows,
        "fib30": fib_row,
    }
    (ROOT / "runtime_results.json").write_text(json.dumps(result, indent=2) + "\n")
    print(f"\nwrote {ROOT / 'runtime_results.json'}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
