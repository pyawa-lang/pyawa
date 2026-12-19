#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 baitang-bt
# SPDX-License-Identifier: MIT OR Apache-2.0
"""**五探针基准**（`docs/DESIGN-JIT.md` §6 的性能门仪器）。

`docs/BENCH-LANGS.md` 的那张表来自一次性测量；本工具把这五个探针固定下来，
让「对 CPython 的倍数」可以随时复现、逐轮比对（`§6.2`：阶段 3 开工前必须入库）。

探针与 `docs/BENCH-LANGS.md` §「负载（5 个形态）」同形：

| 探针 | 内容 | 规模 |
|---|---|---|
| `fib26` | 朴素递归斐波那契 | `fib(26)` |
| `sumr900` | 深度 900 的线性递归求和 | `sumr(900)` |
| `loop_sum` | `while` 循环累加 | 1 000 000 次迭代 |
| `method_call` | 实例方法读字段并累加 | 200 000 次 |
| `dict_lookup` | `d[i & 1023]` 取值并累加 | 200 000 次 |

用法::

    python3 tools/bench_probes.py                  # 只跑 pyawa（target/release/pyawa）
    python3 tools/bench_probes.py --vs-cpython     # 与 CPython 交替跑，出倍数
    python3 tools/bench_probes.py --vs-cpython --jit   # 只给 pyawa 子进程设 PYAWA_JIT=1
    python3 tools/bench_probes.py --runs 5 --pyawa target/debug/pyawa
    python3 tools/bench_probes.py --select dict_lookup,loop_sum

口径（与 `docs/BENCH-LANGS.md` 一致，便于对照）：

- 每轮各实现**交替执行**，避免频率漂移偏向某一侧；
- 取**中位数**，并同时打印 `min`（噪声大时两者一起看）；
- 倍数＝pyawa 时间 ／ CPython 时间（>1 表示更慢）；
- `ns/op` 的分母是**探针声明的迭代数**（`fib26` 用真实调用数，其余用循环次数），
  只作横向对照，不参与判定。
"""
import argparse
import os
import pathlib
import statistics
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent

#: 探针源码。**逐行同形**是刻意的：两侧跑同一份脚本，倍数才有意义。
PROBE = r'''
import time

def fib(n):
    if n < 2:
        return n
    return fib(n - 1) + fib(n - 2)

def sumr(n):
    if n == 0:
        return 0
    return n + sumr(n - 1)

def loop_sum():
    i = 0
    s = 0
    while i < 1000000:
        s += i
        i += 1
    return s

class Box:
    def __init__(self):
        self.x = 0
    def bump(self, v):
        self.x += v
        return self.x

def method_call():
    box = Box()
    i = 0
    while i < 200000:
        box.bump(1)
        i += 1
    return box.x

def dict_lookup():
    d = {}
    i = 0
    while i < 1024:
        d[i] = i
        i += 1
    s = 0
    i = 0
    while i < 200000:
        s += d[i & 1023]
        i += 1
    return s

def measure(title, fn):
    t0 = time.perf_counter()
    fn()
    t1 = time.perf_counter()
    print(f"{title} {t1 - t0:.6f}")

measure("fib26", lambda: fib(26))
measure("sumr900", lambda: sumr(900))
measure("loop_sum", loop_sum)
measure("method_call", method_call)
measure("dict_lookup", dict_lookup)
'''

#: 探针名 → ns/op 的分母（`fib26` 是 `fib(26)` 的真实调用数 2*fib(27)-1）。
UNITS = {
    "fib26": 635621,
    "sumr900": 901,
    "loop_sum": 1000000,
    "method_call": 200000,
    "dict_lookup": 200000,
}

ORDER = ("fib26", "sumr900", "loop_sum", "method_call", "dict_lookup")


def parse(output: str) -> dict[str, float]:
    """从被测进程的 stdout 里抽 `名字 秒数` 行。"""
    found: dict[str, float] = {}
    for line in output.splitlines():
        parts = line.split()
        if len(parts) == 2 and parts[0] in UNITS:
            try:
                found[parts[0]] = float(parts[1])
            except ValueError:
                continue
    return found


def run_once(
    binary: str, script: str, env: dict[str, str] | None = None
) -> dict[str, float] | None:
    """跑一遍脚本；崩溃或没输出全就返回 `None`（由调用方记为该轮无效）。"""
    done = subprocess.run(
        [binary, script], capture_output=True, text=True, check=False, env=env
    )
    if done.returncode != 0:
        return None
    found = parse(done.stdout)
    return found if len(found) == len(UNITS) else None


def measure(
    binary: str, script: str, runs: int, env: dict[str, str] | None = None
) -> dict[str, list[float]] | None:
    samples: dict[str, list[float]] = {name: [] for name in UNITS}
    for _ in range(runs):
        found = run_once(binary, script, env)
        if found is None:
            return None
        for name, value in found.items():
            samples[name].append(value)
    return samples


def main() -> int:
    parser = argparse.ArgumentParser(description="五探针基准（pyawa vs CPython）")
    parser.add_argument("--pyawa", default=str(ROOT / "target/release/pyawa"))
    parser.add_argument("--python", default="python3")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--vs-cpython", action="store_true", help="与 CPython 交替跑并出倍数")
    parser.add_argument(
        "--jit",
        action="store_true",
        help="只给 pyawa 子进程设 PYAWA_JIT=1（CPython 不受影响）",
    )
    parser.add_argument(
        "--select",
        default="",
        help="只跑指定探针（逗号分隔，例如 dict_lookup,loop_sum）",
    )
    args = parser.parse_args()

    if not pathlib.Path(args.pyawa).is_file():
        print(f"找不到 {args.pyawa}（先 cargo build --release -p pyawa-runtime --bin pyawa）")
        return 2

    with tempfile.NamedTemporaryFile("w", suffix=".py", delete=False) as handle:
        handle.write(PROBE)
        script = handle.name

    # `--jit` 只改 pyawa 子进程的环境：CPython 仍跑同一份脚本（`DESIGN-JIT` §6 的对照口径）。
    pyawa_env = {**os.environ, "PYAWA_JIT": "1"} if args.jit else None
    pyawa = measure(args.pyawa, script, args.runs, pyawa_env)
    if pyawa is None:
        print(f"{args.pyawa} 跑五探针失败（退出码非 0 或输出不全）")
        return 2
    python = measure(args.python, script, args.runs) if args.vs_cpython else None
    if args.vs_cpython and python is None:
        print(f"{args.python} 跑五探针失败（退出码非 0 或输出不全）")
        return 2

    wanted = [name.strip() for name in args.select.split(",") if name.strip()] or list(ORDER)
    unknown = [name for name in wanted if name not in UNITS]
    if unknown:
        print(f"未知探针：{', '.join(unknown)}（可选 {', '.join(ORDER)}）")
        return 2

    if args.jit:
        print("pyawa 子进程已装 PYAWA_JIT=1（整帧整数 JIT）")
    header = f"{'probe':<13}{'pyawa ns/op':>13}{'pyawa min':>12}"
    if python is not None:
        header += f"{'cpython ns/op':>15}{'ratio':>9}"
    print(header)
    ratios: list[float] = []
    for name in wanted:
        unit = UNITS[name]
        ours = statistics.median(pyawa[name]) / unit * 1e9
        ours_min = min(pyawa[name]) / unit * 1e9
        row = f"{name:<13}{ours:>13.1f}{ours_min:>12.1f}"
        if python is not None:
            theirs = statistics.median(python[name]) / unit * 1e9
            ratio = ours / theirs if theirs else float("inf")
            ratios.append(ratio)
            row += f"{theirs:>15.1f}{ratio:>8.2f}x"
        print(row)
    if ratios:
        print(f"{'geomean':<13}{'':>13}{'':>12}{'':>15}{statistics.geometric_mean(ratios):>8.2f}x")
    return 0


if __name__ == "__main__":
    sys.exit(main())
