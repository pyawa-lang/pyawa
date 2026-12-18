#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 baitang-bt
# SPDX-License-Identifier: MIT OR Apache-2.0
"""递归调用双探针：fib 与 sumr（防专用块特化）。

用法：
  python3 tools/bench_recursion.py --vs-cpython --runs 5 --pyawa ./target/release/pyawa
  ./target/release/pyawa tools/bench_recursion.py --n 26
"""

from __future__ import annotations

import argparse
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def fib(n: int) -> int:
    """朴素递归斐波那契。"""
    if n < 2:
        return n
    return fib(n - 1) + fib(n - 2)


def sumr(n: int) -> int:
    """深度 n 的线性递归求和（非 fib 形状）。"""
    if n == 0:
        return 0
    return n + sumr(n - 1)


def run_probe_split(fib_n: int, sumr_n: int) -> None:
    """分别跑 fib／sumr（深度可不同：fib 指数、sumr 线性）。"""
    t0 = time.perf_counter()
    fr = fib(fib_n)
    t1 = time.perf_counter()
    sr = sumr(sumr_n)
    t2 = time.perf_counter()
    print(f"fib({fib_n})={fr} {t1 - t0:.6f}")
    print(f"sumr({sumr_n})={sr} {t2 - t1:.6f}")


def measure_binary(
    binary: str, script: Path, fib_n: int, sumr_n: int, runs: int
) -> dict[str, float]:
    """对外部二进制跑脚本，返回各探针中位秒数。"""
    times: dict[str, list[float]] = {"fib": [], "sumr": []}
    for _ in range(runs):
        done = subprocess.run(
            [binary, str(script), "--fib-n", str(fib_n), "--sumr-n", str(sumr_n)],
            capture_output=True,
            text=True,
            cwd=ROOT,
        )
        if done.returncode != 0:
            raise RuntimeError(done.stderr[-400:] or done.stdout[-400:] or f"rc={done.returncode}")
        for line in done.stdout.splitlines():
            if line.startswith("fib("):
                times["fib"].append(float(line.rsplit(None, 1)[-1]))
            elif line.startswith("sumr("):
                times["sumr"].append(float(line.rsplit(None, 1)[-1]))
    return {k: float(statistics.median(v)) for k, v in times.items()}


def main() -> int:
    """CLI：本进程探针，或 --vs-cpython 对比。"""
    ap = argparse.ArgumentParser()
    ap.add_argument("--n", type=int, default=None, help="同时设 fib-n 与 sumr-n（兼容旧用法）")
    ap.add_argument("--fib-n", type=int, default=26)
    ap.add_argument(
        "--sumr-n",
        type=int,
        default=900,
        help="线性递归深度（默认 900，低于双方默认递归上限 1000）",
    )
    ap.add_argument("--vs-cpython", action="store_true")
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--pyawa", default=str(ROOT / "target/release/pyawa"))
    ap.add_argument("--cpython", default="python3.14")
    args = ap.parse_args()
    if args.n is not None:
        args.fib_n = args.n
        args.sumr_n = args.n

    if not args.vs_cpython:
        run_probe_split(args.fib_n, args.sumr_n)
        return 0

    script = Path(__file__).resolve()
    pyawa = measure_binary(args.pyawa, script, args.fib_n, args.sumr_n, args.runs)
    cpy = measure_binary(args.cpython, script, args.fib_n, args.sumr_n, args.runs)
    print(f"fib_n={args.fib_n} sumr_n={args.sumr_n} runs={args.runs} (median seconds)")
    for name in ("fib", "sumr"):
        ratio = pyawa[name] / cpy[name] if cpy[name] > 0 else float("inf")
        print(
            f"  {name:<4}  pyawa={pyawa[name]:.4f}s  cpython={cpy[name]:.4f}s  "
            f"ratio={ratio:.2f}×"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
