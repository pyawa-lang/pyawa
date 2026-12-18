#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
"""同机 bench_hot 对照：pyawa release vs CPython（每档 3 次取中位数）。

用法：
    python3 tools/bench_vs_cpython.py [--pyawa PATH] [--python PATH] [--runs N]
"""
import argparse
import pathlib
import re
import statistics
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))
import bench_hot  # noqa: E402

TITLES = ["baseline", "attribute_read", "attribute_write", "builtin_call"]


def run(binary, source, runs):
    samples = {title: [] for title in TITLES}
    for _ in range(runs):
        out = subprocess.run(
            [str(binary), source],
            check=True,
            capture_output=True,
            text=True,
        ).stdout
        for line in out.splitlines():
            for title in TITLES:
                if line.startswith(title):
                    samples[title].append(float(line.split()[-1]))
    return {title: statistics.median(values) for title, values in samples.items()}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--pyawa", default=str(ROOT / "target/release/pyawa"))
    parser.add_argument("--python", default="python3")
    parser.add_argument("--runs", type=int, default=3)
    args = parser.parse_args()
    with tempfile.NamedTemporaryFile("w", suffix=".py", delete=False) as handle:
        handle.write(bench_hot.PROBE)
        source = handle.name
    pyawa = run(args.pyawa, source, args.runs)
    python = run(args.python, source, args.runs)
    ratios = []
    print(f"{'case':<18}{'pyawa(s)':>10}{'cpython(s)':>12}{'ratio':>9}")
    for title in TITLES:
        base = pyawa[title]
        ref = python[title]
        ratio = base / ref if ref else float("inf")
        ratios.append(ratio)
        print(f"{title:<18}{base:>10.3f}{ref:>12.3f}{ratio:>8.2f}x")
    geo = statistics.geometric_mean(ratios)
    print(f"{'geomean':<18}{'':>10}{'':>12}{geo:>8.2f}x")


if __name__ == "__main__":
    main()
