#!/usr/bin/env python3
"""Measure K0 vs Python source token cost on equivalent tasks.

Run from the repository root:

    uv run --with tiktoken --with 'tokenizers<1' python bench/token_compare.py \
        --deepseek-tokenizer /path/to/deepseek-v3-tokenizer.json

The DeepSeek-V3 tokenizer.json is not stored in this repository. It can be
fetched from:

    https://huggingface.co/deepseek-ai/DeepSeek-V3/resolve/main/tokenizer.json

The script verifies that every K0/Python pair prints the same bytes, that the
Python baseline after `ast.unparse` still prints the same bytes, and that the
K0 files are in `k0 fmt` canonical form before counting anything.
"""

from __future__ import annotations

import argparse
import ast
import hashlib
import json
import pathlib
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent
TASKS = ROOT / "tasks"
DEEPSEEK_URL = "https://huggingface.co/deepseek-ai/DeepSeek-V3/resolve/main/tokenizer.json"


def parse_args() -> argparse.Namespace:
    ap = argparse.ArgumentParser()
    ap.add_argument(
        "--deepseek-tokenizer",
        type=pathlib.Path,
        default=None,
        help="path to DeepSeek-V3 tokenizer.json (omit to skip that tokenizer)",
    )
    ap.add_argument("--k0", default=shutil.which("k0") or str(ROOT.parent / "target/release/k0"))
    ap.add_argument("--out", type=pathlib.Path, default=ROOT / "results.json")
    return ap.parse_args()


def normalize_python(src: str) -> str:
    return ast.unparse(ast.parse(src)) + "\n"


class DeepSeekCounter:
    def __init__(self, path: pathlib.Path):
        from tokenizers import Tokenizer

        self.tok = Tokenizer.from_file(str(path))
        self.name = "deepseek_v3"

    def count(self, text: str) -> int:
        return len(self.tok.encode(text).ids)


class TiktokenCounter:
    def __init__(self, name: str):
        import tiktoken

        self.tok = tiktoken.get_encoding(name)
        self.name = name

    def count(self, text: str) -> int:
        return len(self.tok.encode(text, disallowed_special=()))


def run(cmd: list[str], stdin: bytes) -> subprocess.CompletedProcess[bytes]:
    return subprocess.run(cmd, input=stdin, stdout=subprocess.PIPE, stderr=subprocess.PIPE)


def main() -> int:
    args = parse_args()
    tasks = sorted(TASKS.glob("*.k0"))
    if not tasks:
        print("no bench/tasks/*.k0 found", file=sys.stderr)
        return 2

    counters = [DeepSeekCounter(args.deepseek_tokenizer)] if args.deepseek_tokenizer else []
    counters += [TiktokenCounter("o200k_base"), TiktokenCounter("cl100k_base")]
    tokenizer_meta = {}
    if args.deepseek_tokenizer:
        h = hashlib.sha256(args.deepseek_tokenizer.read_bytes()).hexdigest()
        tokenizer_meta["deepseek_v3"] = {"url": DEEPSEEK_URL, "sha256": h}
    tokenizer_meta.update({n: {} for n in ("o200k_base", "cl100k_base")})

    stdin_path = ROOT / "wordcount.in"
    word_stdin = stdin_path.read_bytes() if stdin_path.exists() else b""
    result_tasks = []
    totals = {c.name: {"k0": 0, "python": 0, "python_normalized": 0} for c in counters}
    char_totals = {"k0": 0, "python": 0, "python_normalized": 0}
    byte_totals = {"k0": 0, "python": 0, "python_normalized": 0}

    for k0_path in tasks:
        name = k0_path.stem
        py_path = k0_path.with_suffix(".py")
        k0_src = k0_path.read_text(encoding="utf-8")
        py_src = py_path.read_text(encoding="utf-8")
        py_norm = normalize_python(py_src)
        data = word_stdin if "wordcount" in name else b""

        # K0 sources must already be canonical.
        fmt = run([args.k0, "fmt", str(k0_path)], b"")
        if fmt.returncode != 0:
            print(fmt.stderr.decode(), file=sys.stderr)
            return 1
        if fmt.stdout.decode("utf-8").strip() != k0_src.strip():
            print(f"{k0_path} is not canonical; run `k0 fmt -w {k0_path}`", file=sys.stderr)
            return 1

        # Every variant must produce the same stdout bytes and exit status.
        k0_out = run([args.k0, "run", str(k0_path)], data)
        py_out = run([sys.executable, str(py_path)], data)
        norm_out = run([sys.executable, "-c", py_norm], data)
        for label, out in (("python", py_out), ("python_normalized", norm_out)):
            if (out.returncode, out.stdout) != (k0_out.returncode, k0_out.stdout):
                print(f"{name}: {label} output differs from K0", file=sys.stderr)
                print("K0:", k0_out.stdout[:500], k0_out.stderr[:500], file=sys.stderr)
                print(label, out.stdout[:500], out.stderr[:500], file=sys.stderr)
                return 1

        row = {
            "name": name,
            "equal_output": True,
            "chars": {"k0": len(k0_src), "python": len(py_src), "python_normalized": len(py_norm)},
            "bytes": {
                "k0": len(k0_src.encode()),
                "python": len(py_src.encode()),
                "python_normalized": len(py_norm.encode()),
            },
            "tokens": {},
        }
        for key in ("k0", "python", "python_normalized"):
            char_totals[key] += row["chars"][key]
            byte_totals[key] += row["bytes"][key]
        for c in counters:
            counts = {
                "k0": c.count(k0_src),
                "python": c.count(py_src),
                "python_normalized": c.count(py_norm),
            }
            row["tokens"][c.name] = counts
            for key, v in counts.items():
                totals[c.name][key] += v
        result_tasks.append(row)

    def pct(base: int, k0: int) -> float:
        return round(100.0 * (base - k0) / base, 1) if base else 0.0

    summary = {}
    for c in counters:
        t = totals[c.name]
        summary[c.name] = {
            **t,
            "reduction_vs_python_pct": pct(t["python"], t["k0"]),
            "reduction_vs_python_normalized_pct": pct(t["python_normalized"], t["k0"]),
        }

    k0_version = run([args.k0, "version"], b"").stdout.decode().strip().replace("k0 ", "")
    result = {
        "k0_version": k0_version,
        "python": sys.version.split()[0],
        "method": {
            "k0": "canonical form emitted by `k0 fmt`; whitespace only where required",
            "python": "idiomatic sources stored in bench/tasks",
            "python_normalized": "ast.unparse(ast.parse(source)) + newline; comments, blank lines, and original layout removed",
            "counted": "UTF-8 source text only; encoders are applied to the complete file",
        },
        "tokenizer_meta": tokenizer_meta,
        "char_totals": char_totals,
        "byte_totals": byte_totals,
        "totals": totals,
        "summary": summary,
        "tasks": result_tasks,
    }
    args.out.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n")

    print(f"K0 {result['k0_version']} vs CPython {result['python']}; {len(tasks)} tasks; all outputs equal\n")
    print(f"{'task':<18}" + "".join(f" {c.name:>26}" for c in counters))
    print(f"{'':<18}" + "".join(f" {'K0 / Py / PyNorm':>26}" for _ in counters))
    for row in result_tasks:
        cells = []
        for c in counters:
            v = row["tokens"][c.name]
            cells.append(f" {v['k0']:>7} / {v['python']:>5} / {v['python_normalized']:>5}".rjust(27))
        print(f"{row['name']:<18}" + "".join(cells))
    print(f"\n{'TOTAL':<18}" + "".join(
        f" {totals[c.name]['k0']:>7} / {totals[c.name]['python']:>5} / {totals[c.name]['python_normalized']:>5}".rjust(27)
        for c in counters
    ))
    print()
    for c in counters:
        s = summary[c.name]
        print(
            f"{c.name}: K0 {s['k0']} vs Python {s['python']} (-{s['reduction_vs_python_pct']}%), "
            f"vs Python-normalized {s['python_normalized']} (-{s['reduction_vs_python_normalized_pct']}%)"
        )
    print(f"\nwrote {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
