#!/usr/bin/env python3
"""Small, reproducible code-generation A/B harness for K0 vs Python.

The harness asks an OpenAI-compatible chat model to write complete programs
for language-neutral tasks, runs each program, compares stdout with a trusted
reference, and sends compile/runtime diagnostics back for a bounded number of
repair turns. No API credentials are stored here: pass the NAME of an
environment variable via --api-key-env.

    # harness smoke test, no network:
    python3 bench/ai_eval.py --mock --out bench/ai_eval_mock.json

    # real run (example):
    K0_EVAL_API_KEY=... python3 bench/ai_eval.py \
        --base-url https://api.example.com/v1 --model some-model \
        --language both --max-repairs 1 --out bench/ai_eval_results.json

The real multi-model run is intentionally not claimed in the checked-in docs
unless a results file with "mode": "api" exists. --mock uses the reference
programs as canned responses and only checks the harness end to end.
"""
from __future__ import annotations

import argparse
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent
TASKS = ROOT / "tasks"
TASK_SPECS = [
    ("t1_fib", "define a recursive function fib(n) with fib(0)=0, fib(1)=1, and print fib(25)"),
    ("t2_fizzbuzz", "print the numbers 1 through 100, one per line, replacing multiples of 3 with Fizz, multiples of 5 with Buzz, and multiples of both with FizzBuzz"),
    ("t3_quicksort", "sort the list [5,3,9,1,5,2,8] with quicksort and print the sorted list"),
    ("t5_tail_sum", "using a tail-recursive function with an accumulator, print the sum of integers 1 through 1000000"),
    ("t6_primes", "print all prime numbers below 30 as a list"),
    ("t7_compose", "define higher-order functions twice(f) and compose(f,g), then print compose(x -> x + 1, twice(x -> x * 2))(3)"),
]


def run(cmd: list[str], timeout: int = 60) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, timeout=timeout)


def expected_output(k0_bin: str, task_id: str) -> str:
    out = run([k0_bin, "run", str(TASKS / f"{task_id}.k0")])
    if out.returncode != 0:
        raise SystemExit(f"reference {task_id} failed: {out.stderr}")
    return out.stdout


def clean_code(text: str) -> str:
    text = text.strip()
    if text.startswith("```"):
        lines = text.splitlines()
        if lines and lines[0].startswith("```"):
            lines = lines[1:]
        if lines and lines[-1].strip() == "```":
            lines = lines[:-1]
        text = "\n".join(lines).strip() + "\n"
    return text


def prompt_for(language: str, task: str, expected: str, k0_spec: str | None) -> tuple[str, str]:
    if language == "k0":
        system = (
            "You are an expert K0 programmer. K0 is a small statically typed expression "
            "language. Here is the complete current K0 specification:\n\n"
            + (k0_spec or "")
            + "\nReturn only a complete runnable K0 program. Do not use markdown fences or explanations."
        )
    else:
        system = (
            "You are an expert Python 3 programmer. Return only a complete runnable Python 3 "
            "program. Do not use markdown fences or explanations."
        )
    user = (
        f"Write a {language} program that will {task}. The program must print exactly:\n"
        f"<<<{expected}>>>\n"
        "between the delimiters (the delimiters are not part of the output)."
    )
    return system, user


def run_candidate(language: str, k0_bin: str, code: str) -> tuple[bool, str, str]:
    suffix = ".k0" if language == "k0" else ".py"
    with tempfile.TemporaryDirectory(prefix="k0-ai-eval-") as d:
        path = pathlib.Path(d) / ("program" + suffix)
        path.write_text(code)
        try:
            cmd = [k0_bin, "run", str(path)] if language == "k0" else [sys.executable, str(path)]
            out = run(cmd)
        except subprocess.TimeoutExpired:
            return False, "", "timeout after 60 seconds"
        return out.returncode == 0, out.stdout, out.stderr


def api_chat(base_url: str, api_key: str, model: str, messages: list[dict[str, str]]) -> tuple[str, int, int]:
    body = json.dumps({"model": model, "messages": messages, "temperature": 0, "max_tokens": 1600}).encode()
    req = urllib.request.Request(
        base_url.rstrip("/") + "/chat/completions",
        data=body,
        headers={"Content-Type": "application/json", "Authorization": f"Bearer {api_key}"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=180) as resp:
            data = json.loads(resp.read().decode())
    except (urllib.error.URLError, TimeoutError, json.JSONDecodeError) as e:
        raise SystemExit(f"model request failed: {e}")
    text = data["choices"][0]["message"]["content"]
    usage = data.get("usage") or {}
    return text, int(usage.get("prompt_tokens", 0)), int(usage.get("completion_tokens", 0))


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--k0", default=os.environ.get("K0_BIN") or shutil.which("k0") or str(ROOT.parent / "target/release/k0"))
    ap.add_argument("--base-url", default=os.environ.get("K0_EVAL_BASE_URL"))
    ap.add_argument("--model", default=os.environ.get("K0_EVAL_MODEL"))
    ap.add_argument("--api-key-env", default="K0_EVAL_API_KEY")
    ap.add_argument("--language", choices=["k0", "python", "both"], default="both")
    ap.add_argument("--max-repairs", type=int, default=1)
    ap.add_argument("--out", default=str(ROOT / "ai_eval_results.json"))
    ap.add_argument("--mock", action="store_true", help="use reference programs as canned responses; no network")
    ap.add_argument("--dry-run", action="store_true", help="validate tasks/references and print their expected outputs")
    args = ap.parse_args()

    k0_spec = run([args.k0, "spec"]).stdout
    refs = {}
    for task_id, prompt in TASK_SPECS:
        exp = expected_output(args.k0, task_id)
        refs[task_id] = (prompt, exp)
        if args.dry_run:
            print(f"{task_id}: {prompt!r} -> {exp!r}")
    if args.dry_run:
        print(f"{len(refs)} tasks validated")
        return 0

    if args.mock:
        languages = ["k0", "python"] if args.language == "both" else [args.language]
    else:
        if not args.base_url or not args.model:
            ap.error("--base-url and --model (or K0_EVAL_BASE_URL/K0_EVAL_MODEL) are required unless --mock/--dry-run")
        api_key = os.environ.get(args.api_key_env)
        if not api_key:
            ap.error(f"missing API key in environment variable {args.api_key_env}")
        languages = ["k0", "python"] if args.language == "both" else [args.language]

    results = []
    for language in languages:
        prompt_tokens = completion_tokens = 0
        passed = 0
        for task_id, prompt in TASK_SPECS:
            _, expected = refs[task_id]
            system, user = prompt_for(language, prompt, expected, k0_spec)
            messages = [{"role": "system", "content": system}, {"role": "user", "content": user}]
            ok = False
            code = ""
            error = ""
            attempts = 0
            for attempt in range(args.max_repairs + 1):
                attempts = attempt + 1
                if args.mock:
                    ref = TASKS / (f"{task_id}.k0" if language == "k0" else f"{task_id}.py")
                    code = ref.read_text()
                else:
                    text, pt, ct = api_chat(args.base_url, api_key, args.model, messages)
                    prompt_tokens += pt
                    completion_tokens += ct
                    code = clean_code(text)
                ok, stdout, stderr = run_candidate(language, args.k0, code)
                ok = ok and stdout == expected
                if ok:
                    break
                # A wrong answer is feedback too; keep the server's diagnostic.
                error = stderr or f"stdout mismatch: expected {expected!r}, got {stdout!r}"
                messages += [
                    {"role": "assistant", "content": code},
                    {"role": "user", "content": "The program failed. Fix it and return only the complete program.\n" + error},
                ]
            passed += 1 if ok else 0
            results.append(
                {
                    "task": task_id,
                    "language": language,
                    "ok": ok,
                    "attempts": attempts,
                    "code": code,
                    "error": error if not ok else "",
                    "expected": expected,
                }
            )
            print(f"{language:6} {task_id:14} {'PASS' if ok else 'FAIL'} attempts={attempts}")
        results.append({"summary": {"language": language, "passed": passed, "total": len(TASK_SPECS), "prompt_tokens": prompt_tokens, "completion_tokens": completion_tokens}})

    mode = "mock" if args.mock else "api"
    report = {"mode": mode, "model": None if args.mock else args.model, "base_url": None if args.mock else args.base_url, "k0_version": run([args.k0, "version"]).stdout.strip(), "max_repairs": args.max_repairs, "results": results}
    pathlib.Path(args.out).write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n")
    print(f"wrote {args.out} (mode={mode})")
    return 0 if all(r.get("ok", True) for r in results if "summary" not in r) else 1


if __name__ == "__main__":
    raise SystemExit(main())
