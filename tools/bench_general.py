#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 baitang-bt
# SPDX-License-Identifier: MIT OR Apache-2.0
"""普通调用三档探针（B 战役门槛用）：属性读／写／全局，对照 CPython。

用法::
    ./target/release/pyawa tools/bench_general.py
    python3 tools/bench_general.py --vs-cpython
"""
from __future__ import annotations

import argparse
import pathlib
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent

PROBE = r"""
import time

N = 200_000

class Box:
    def __init__(self):
        self.x = 0
    def read(self):
        return self.x
    def write(self, v):
        self.x = v

g = 0

def bump_global():
    global g
    g = g + 1
    return g

def measure(title, fn):
    t0 = time.perf_counter()
    fn()
    t1 = time.perf_counter()
    print(f"{title} {t1 - t0:.6f}")

def attribute_read():
    b = Box()
    for _ in range(N):
        b.read()

def attribute_write():
    b = Box()
    for i in range(N):
        b.write(i)

def global_call():
    for _ in range(N):
        bump_global()

measure("attribute_read", attribute_read)
measure("attribute_write", attribute_write)
measure("global_call", global_call)
"""


def run_binary(binary: str, runs: int) -> dict[str, float]:
    samples = {"attribute_read": [], "attribute_write": [], "global_call": []}
    with tempfile.NamedTemporaryFile("w", suffix=".py", delete=False) as handle:
        handle.write(PROBE)
        source = handle.name
    for _ in range(runs):
        out = subprocess.run(
            [binary, source],
            check=True,
            capture_output=True,
            text=True,
        ).stdout
        for line in out.splitlines():
            for title in samples:
                if line.startswith(title):
                    samples[title].append(float(line.split()[-1]))
    return {title: statistics.median(values) for title, values in samples.items()}


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--vs-cpython", action="store_true")
    parser.add_argument("--pyawa", default=str(ROOT / "target/release/pyawa"))
    parser.add_argument("--python", default="python3.14")
    parser.add_argument("--runs", type=int, default=3)
    args = parser.parse_args()
    if args.vs_cpython:
        pyawa = run_binary(args.pyawa, args.runs)
        cpy = run_binary(args.python, args.runs)
        ratios = []
        print(f"{'case':<18}{'pyawa(s)':>10}{'cpython(s)':>12}{'ratio':>9}")
        for title in ("attribute_read", "attribute_write", "global_call"):
            ratio = pyawa[title] / cpy[title] if cpy[title] else float("inf")
            ratios.append(ratio)
            print(f"{title:<18}{pyawa[title]:>10.3f}{cpy[title]:>12.3f}{ratio:>8.2f}x")
        print(f"{'geomean':<18}{'':>10}{'':>12}{statistics.geometric_mean(ratios):>8.2f}x")
        return 0
    # 直接当 pyawa 脚本跑
    namespace: dict = {"__name__": "__main__", "time": time}
    exec(compile(PROBE, "tools/bench_general.py", "exec"), namespace)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
