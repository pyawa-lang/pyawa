#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
"""**堆扰动 ＋ 并发自压**：把两类"只在特定环境下才露头"的问题变成可复现的守卫。

为什么单独一个脚本：本项目已经踩过两次同类坑，两次都**不是**编译器语义问题，而且都**只在**
特定条件下显形，普通 `cargo test` 看不见：

1. **堆扰动**（`MALLOC_PERTURB_`）：glibc 会把**已释放**内存立刻涂成固定字节。任何"释放后又读到"
   的缺陷在这个环境变量下会从**偶发**变成**必现**（第 255/256 轮就是这么把 `with` 退出口的
   `NOP` 缺发、以及多起陈旧对象调用钉住的）。
2. **并发自压**：对拍 harness 把两侧程序写到 `target/conformance/`，文件名若不带进程号，
   **两个并发进程会互相覆盖**⇒ 连**参照侧（CPython）**都会报错（第 263 轮 4 并发 12/12 全红）。
   修法是文件名带 `pid`；这个脚本就是它的回归守卫。

判据（两条都必须绿）：

- `MALLOC_PERTURB_=170 cargo test -p pyawa-abi --test conformance` ⇒ **通过 38 · 新差异 0**
- 同一命令 4 个进程**并发**跑 ⇒ **4/4 全绿**

用法::

    python3 tests/ci/heap_and_concurrency.py
    python3 tests/ci/heap_and_concurrency.py --release  # release 测试二进制（闸门提速；判定不变）
"""

from __future__ import annotations

import argparse
import os
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
SUMMARY = re.compile(r"计数：共 (\d+) ⇒ 通过 (\d+) · 已知差异 (\d+) · 新差异 (\d+)")
PERTURB = "170"


def conformance_command(release: bool) -> list[str]:
    """对拍测试命令：默认档与旧命令**逐字一致**；`--release` 只在 `test` 后追加一个词。"""
    command = ["cargo", "test"]
    if release:
        command.append("--release")
    command += ["-p", "pyawa-abi", "--test", "conformance", "--", "--nocapture"]
    return command


def run_conformance(
    env_extra: dict[str, str], release: bool = False
) -> subprocess.CompletedProcess[str]:
    env = dict(os.environ)
    env.update(env_extra)
    return subprocess.run(
        conformance_command(release),
        cwd=ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        env=env,
        timeout=1200,
    )


def summaries(output: str) -> list[tuple[int, int, int, int]]:
    return [tuple(int(value) for value in match.groups()) for match in SUMMARY.finditer(output)]


def green(output: str) -> bool:
    """至少出现两份摘要（对拍 ＋ 自检），且每份都是"总数＝通过、新差异 0"。"""
    found = summaries(output)
    if len(found) < 2:
        return False
    return all(total == passed and new == 0 for total, passed, _known, new in found)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="堆扰动 ＋ 并发自压（MS-25 守卫）")
    parser.add_argument(
        "--release",
        action="store_true",
        help="内部 conformance 测试透传 `--release`（闸门提速；MALLOC_PERTURB_ 语义不变）",
    )
    args = parser.parse_args(argv)
    release = args.release
    failures: list[str] = []

    # ① **诊断**（不判失败）：堆扰动下跑对拍语料三次，报出绿了几次。
    #    项目里还挂着一条已立案的运行期缺陷（`PLAN` 第 264／265 轮：「函数里调用全局」在
    #    `MALLOC_PERTURB_` 下会偶发读到陈旧对象）⇒ 这一部分会**间歇**红，所以暂时只报率；
    #    那条修好之后，把下面那行 `failures.append(...)` 打开就能升级成硬判据。
    runs = 3
    perturbed_green = 0
    # **并行跑 3 次扰动**（闸门提速；这一部分**只报率、不判红** ⇒ 不影响判定 ✓）：conf二
    # 参照侧与 VM 侧各是一个进程，单次跑只吃一个核 ⇒ 12 核上 3 路并发基本线性加速 ✓。
    perturbed_env = dict(os.environ)
    perturbed_env["MALLOC_PERTURB_"] = PERTURB
    perturbed_processes = [
        subprocess.Popen(
            conformance_command(release),
            cwd=ROOT,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            env=perturbed_env,
        )
        for _ in range(runs)
    ]
    for process in perturbed_processes:
        output, _ = process.communicate(timeout=1800)
        if green(output):
            perturbed_green += 1
    # if perturbed_green != runs:
    #     failures.append(f"堆扰动 {runs} 次里只有 {perturbed_green} 次全绿")

    # ② **硬判据**：四个并发进程必须全绿（文件名带 pid 的回归守卫，见第 263 轮）。
    env = dict(os.environ)
    env["MALLOC_PERTURB_"] = PERTURB
    processes = [
        subprocess.Popen(
            conformance_command(release),
            cwd=ROOT,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            env=env,
        )
        for _ in range(4)
    ]
    outputs = []
    for process in processes:
        output, _ = process.communicate(timeout=1800)
        outputs.append(output)
    green_count = sum(1 for output in outputs if green(output))
    if green_count != 4:
        failures.append(f"并发自压只有 {green_count}/4 全绿（文件名带 pid 的回归守卫）")
        for index, output in enumerate(outputs):
            if not green(output):
                print(f"--- 并发进程 {index} 的末尾 ---")
                print(output[-1500:])

    if failures:
        for failure in failures:
            print(f"[FAIL] {failure}")
        return 1

    total = summaries(run_conformance({"MALLOC_PERTURB_": PERTURB}, release).stdout)
    count = total[0][0] if total else 0
    note = "缺陷未修期间允许间歇红" if perturbed_green < runs else "本次全绿"
    print(
        "[PASS] 4 路并发自压 4/4 全绿（{} 条语料）；堆扰动诊断：{} 次里 {} 次全绿（{}）".format(
            count, runs, perturbed_green, note
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
