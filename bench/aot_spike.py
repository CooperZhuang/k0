#!/usr/bin/env python3
"""Time the numeric-subset AOT->C prototype against the bytecode VM.

Not a full-language benchmark: only pure Int/Bool functions and a final Int
expression are accepted by `k0 aot` (see src/aot.rs / E0504).  Requires a host
C compiler (`cc`) and rewrites temporary sources.  Writes aot_results.json.
"""
from __future__ import annotations

import json
import os
import pathlib
import shutil
import statistics
import subprocess
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent
K0 = os.environ.get("K0_BIN") or str(ROOT.parent / "target/release/k0")
CC = os.environ.get("CC") or shutil.which("cc") or "cc"
WORKLOADS = [
    ("fib25", "fib(n)=n<2?n:fib(n-1)+fib(n-2);fib(25)", 5),
    ("fib30", "fib(n)=n<2?n:fib(n-1)+fib(n-2);fib(30)", 3),
    ("tail_sum", "sum(n,a)=n==0?a:sum(n-1,a+n);sum(1000000,0)", 5),
]


def timed(cmd: list[str]) -> tuple[float, str]:
    t = time.perf_counter()
    p = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    ms = (time.perf_counter() - t) * 1000
    if p.returncode != 0:
        raise SystemExit(f"{cmd} failed: {p.stderr}")
    return ms, p.stdout


def main() -> int:
    with tempfile.TemporaryDirectory(prefix="k0-aot-bench-") as d:
        d = pathlib.Path(d)
        rows = []
        for name, source, runs in WORKLOADS:
            src = d / f"{name}.k0"
            cfile = d / f"{name}.c"
            exe = d / f"{name}.bin"
            src.write_text(source + "\n")
            _, want = timed([K0, "eval", source])
            a, _ = timed([K0, "aot", "-o", str(cfile), str(src)])
            b, _ = timed([CC, "-O3", "-o", str(exe), str(cfile)])
            got = subprocess.run([str(exe)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            if got.returncode != 0 or got.stdout != want:
                raise SystemExit(f"{name}: output mismatch {got.stdout!r} vs {want!r} {got.stderr}")
            _, _ = timed([K0, "eval", source])
            _, _ = timed([str(exe)]) if False else (0, "")
            vm = []
            aot = []
            for _ in range(runs):
                ms, _ = timed([K0, "eval", source])
                vm.append(ms)
                ms, _ = timed([str(exe)])
                aot.append(ms)
            vm_med = statistics.median(vm)
            aot_med = statistics.median(aot)
            rows.append(
                {
                    "name": name,
                    "source": source,
                    "runs": runs,
                    "vm_ms_median": round(vm_med, 2),
                    "aot_ms_median": round(aot_med, 2),
                    "speedup": round(vm_med / aot_med, 2),
                    "output": want.strip(),
                    "aot_emit_ms": round(a, 1),
                    "cc_ms": round(b, 1),
                }
            )
            print(f"{name:<10} VM {vm_med:8.2f} ms   AOT {aot_med:8.2f} ms   x{vm_med / aot_med:.2f}  (cc {b:.0f} ms)")
        cc_version = subprocess.run([CC, "--version"], stdout=subprocess.PIPE, text=True).stdout.splitlines()[0]
        result = {
            "mode": "prototype-numeric-subset",
            "k0_version": subprocess.run([K0, "version"], stdout=subprocess.PIPE, text=True).stdout.strip(),
            "cc": cc_version,
            "method": "wall clock subprocess; median of listed runs; VM uses `k0 eval SOURCE`; AOT binary compiled by `k0 aot` + `cc -O3`; emit and cc times are separate one-off numbers; stdout checked equal",
            "workloads": rows,
        }
        (ROOT / "aot_results.json").write_text(json.dumps(result, indent=2) + "\n")
        print("wrote", ROOT / "aot_results.json")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
