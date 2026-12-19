#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 baitang-bt
# SPDX-License-Identifier: MIT OR Apache-2.0
"""从参照实现**探测** `_socket` 的常量，生成
`crates/pyawa-stdlib/src/_socket_constants.rs`（整型表 ＋ 字符串表，各两平台臂 ＋ 宿主选择）。

`CM-20`：模块**必须**暴露**宿主平台**的数字。CPython 的 `_socket` 常量就是按平台编进去的
（Linux 的 `SOL_SOCKET=1`／`SO_REUSEADDR=2`，Darwin 的 `SOL_SOCKET=65535`／`SO_REUSEADDR=4`；
实测 166 个公有名字异号），因此这里不能只有一张表。

**两臂怎么来**：没有任何一台机器能探测另一个平台，所以本脚本每次只刷新**本机那一臂**，
另一臂从现有生成物里原样搬回来（不猜、不插值）。这样 Linux 上跑一次刷新 Linux 臂、
macOS 上跑一次刷新 macOS 臂，两边互不破坏。

**名字集合也是探测结果**：Linux 有 456 个整数名（含 `AF_ALG`／`TCP_REPAIR` 一族）＋
2 个字符串常量（`BDADDR_ANY`／`BDADDR_LOCAL`，蓝牙），Darwin 只有 192 个整数名、
**没有**那两个字符串常量 —— 名字不在本机 `_socket` 里就不登记（参照那边本来就是
`AttributeError`）。

用法::

    python3 tools/gen_socket_constants.py          # 刷新本机那一臂
    python3 tools/gen_socket_constants.py --check  # 只比对，不改文件（CI 用）

首次运行（`_socket_constants.rs` 还不存在）时，Linux 臂从 `_socket_module.rs` 里的旧表
搬出来——那正是当年在 Linux 上探测的那两张表。
"""

from __future__ import annotations

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
OUT = ROOT / "crates/pyawa-stdlib/src/_socket_constants.rs"
MODULE = ROOT / "crates/pyawa-stdlib/src/_socket_module.rs"

INT_ENTRY = re.compile(r'\("([A-Za-z_][A-Za-z0-9_]*)",\s*(-?\d+)\)')
STR_ENTRY = re.compile(r'\("([A-Za-z_][A-Za-z0-9_]*)"\s*,\s*"([^"]*)"\)')
ARM_BLOCK = re.compile(
    r"pub\(crate\) const (?:INT|STR)_CONSTANTS_(?P<arm>LINUX|MACOS): &\[\(&str, &?\w+\)\] = &\[\n"
    r"(?P<body>.*?)\n\];",
    re.S,
)
INT_TABLE_START = "const INT_CONSTANTS: &[(&str, i64)] = &["
STR_TABLE_START = 'const STR_CONSTANTS: &[(&str, &str)] = &['

#: 本机对应哪一臂。
LOCAL_ARM = "MACOS" if sys.platform == "darwin" else "LINUX"
OTHER_ARM = "LINUX" if LOCAL_ARM == "MACOS" else "MACOS"
ARM_LABEL = {"LINUX": "Linux", "MACOS": "macOS（Darwin）"}


def parse_int_entries(body: str) -> list[tuple[str, int]]:
    """从一段 `("名", 值),` 文本里取出整数条目（按名字排序、去重）。"""
    seen: dict[str, int] = {}
    for name, value in INT_ENTRY.findall(body):
        seen.setdefault(name, int(value))
    return sorted(seen.items())


def parse_str_entries(body: str) -> list[tuple[str, str]]:
    """从一段 `("名", "值"),` 文本里取出字符串条目（按名字排序、去重）。"""
    seen: dict[str, str] = {}
    for name, value in STR_ENTRY.findall(body):
        seen.setdefault(name, value)
    return sorted(seen.items())


def existing_arms() -> dict[tuple[str, str], str]:
    """读现有生成物里的各臂正文（键是 `(表名, 臂名)`）；文件不存在时返回空。"""
    if not OUT.exists():
        return {}
    text = OUT.read_text(encoding="utf-8")
    arms: dict[tuple[str, str], str] = {}
    for table in ("INT", "STR"):
        pattern = re.compile(
            rf"pub\(crate\) const {table}_CONSTANTS_(?P<arm>LINUX|MACOS): &\[\(&str, [^)]*\)\] = &\[\n"
            r"(?P<body>.*?)\n\];",
            re.S,
        )
        for match in pattern.finditer(text):
            arms[(table, match["arm"])] = match["body"]
    return arms


def bootstrap_from_module(table: str) -> str:
    """首次运行：从 `_socket_module.rs` 的旧表里搬 Linux 臂（那两张表就是在 Linux 上测的）。"""
    text = MODULE.read_text(encoding="utf-8")
    start_marker = INT_TABLE_START if table == "INT" else STR_TABLE_START
    start = text.find(start_marker)
    if start < 0:
        raise SystemExit(f"{MODULE} 里找不到旧表（{start_marker}），无法初始化 {table} 的 Linux 臂")
    body = text[start + len(start_marker) :]
    end = body.find("\n];")
    if end < 0:
        raise SystemExit("旧表没有结束标记 `];`")
    return body[:end]


def probe_local() -> tuple[list[tuple[str, int]], list[tuple[str, str]]]:
    """探测本机 `_socket` 的公有常量（只取大写、无下划线开头的名字）。

    分成两张表：整数常量与字符串常量（`BDADDR_*` 是 Linux 构建才有的字符串常量，
    Darwin 的 `_socket` 没有它们 ⇒ macOS 臂为空，参照那边同样是 `AttributeError`）。
    """
    import _socket

    ints: list[tuple[str, int]] = []
    strs: list[tuple[str, str]] = []
    for name in sorted(dir(_socket)):
        if not name.isupper() or name.startswith("_"):
            continue
        value = getattr(_socket, name)
        if isinstance(value, int):
            ints.append((name, int(value)))
        elif isinstance(value, str):
            strs.append((name, value))
    return ints, strs


def render_int_arm(arm: str, entries: list[tuple[str, int]]) -> list[str]:
    """渲染整型常量的一臂（每行 4 条，和旧表的排版一致，便于 diff）。"""
    lines = [
        f"/// {ARM_LABEL[arm]} 臂的整型常量（在该平台上由 `tools/gen_socket_constants.py`"
        " 探测 `_socket` 生成）。"
    ]
    lines.append(f"pub(crate) const INT_CONSTANTS_{arm}: &[(&str, i64)] = &[")
    for index in range(0, len(entries), 4):
        chunk = ", ".join(f'("{name}", {value})' for name, value in entries[index : index + 4])
        lines.append(f"    {chunk},")
    lines.append("];")
    return lines


def render_str_arm(arm: str, entries: list[tuple[str, str]]) -> list[str]:
    """渲染字符串常量的一臂（本机没有这类常量时给空表，并说明空缺是真的）。"""
    label = ARM_LABEL[arm]
    if entries:
        lines = [f"/// {label} 臂的字符串常量（同一次探测；`BDADDR_*` 只有 Linux 构建有）。"]
    else:
        lines = [f"/// {label} 臂的字符串常量：**本机没有**（参照的 `_socket` 同样不给这些名字）。"]
    lines.append(f"pub(crate) const STR_CONSTANTS_{arm}: &[(&str, &str)] = &[")
    for name, value in entries:
        lines.append(f'    ("{name}", "{value}"),')
    lines.append("];")
    return lines


SELECTOR_INT = [
    "",
    "/// 宿主平台的那一臂（`CM-20`）。",
    "///",
    "/// 用 `cfg!()` 而不是 `#[cfg(target_os)]` 属性：`pyawa-stdlib` 被 `T-CX-4` 禁止平台属性",
    "/// （`CONSTRAINTS.md` §3.1）。这里只是**编译期选一张常量表**，不碰任何平台 I/O ——",
    "/// 真正的平台调用仍只在 `pyawa-runtime` 的能力提供者里。",
    "///",
    "/// 其它平台（Windows）沿用 Linux 臂：Winsock 的选项号是另一套，本片不承诺",
    "/// （`net_windows.rs` 自己按名字翻译，不读这张表）。",
    'pub(crate) const INT_CONSTANTS: &[(&str, i64)] = if cfg!(target_os = "macos") {',
    "    INT_CONSTANTS_MACOS",
    "} else {",
    "    INT_CONSTANTS_LINUX",
    "};",
    "",
    "/// 宿主平台的字符串常量臂（选择方式同上）。",
    'pub(crate) const STR_CONSTANTS: &[(&str, &str)] = if cfg!(target_os = "macos") {',
    "    STR_CONSTANTS_MACOS",
    "} else {",
    "    STR_CONSTANTS_LINUX",
    "};",
    "",
]


def render(ints: dict[str, list[tuple[str, int]]], strs: dict[str, list[tuple[str, str]]]) -> str:
    lines = [
        "//! `_socket` 的常量（由 `tools/gen_socket_constants.py` 探测参照实现生成）。",
        "//!",
        "//! `CM-20`：模块**必须**暴露**宿主平台**的数字。CPython 的 `_socket` 常量按平台编进去",
        "//! （Darwin 与 Linux 有 166 个整数名异号），所以每张表都有**两臂**：每臂只在对应平台上",
        "//! 由生成脚本刷新，另一臂原样保留。**禁止**手改本文件。",
        "//!",
        "//! 名字集合也随平台：Linux 456 个整数名 ＋ 2 个字符串常量（`AF_ALG`／`TCP_REPAIR`／",
        "//! `BDADDR_*` 一族），Darwin 192 个整数名、没有字符串常量（另有 `CAPI`／`CMSG_LEN`／",
        "//! `CMSG_SPACE` 不是常量，不在这两张表里）—— 本机没有的名字不登记",
        "//! （参照那边同样是 `AttributeError`）。",
        "",
    ]
    # 两臂按固定次序输出（Linux 在前），与本机刷新哪一臂无关 ⇒ diff 稳定。
    for arm in ("LINUX", "MACOS"):
        lines += render_int_arm(arm, ints[arm])
        lines.append("")
    for arm in ("LINUX", "MACOS"):
        lines += render_str_arm(arm, strs[arm])
        lines.append("")
    lines += SELECTOR_INT
    return "\n".join(lines)


def main(argv: list[str]) -> int:
    check_only = "--check" in argv
    saved = existing_arms()

    def pick(table: str, arm: str, parser):
        """取某一臂：优先用现有生成物里的那一臂，没有才从旧模块文件里搬 Linux 臂。"""
        body = saved.get((table, arm))
        if body is not None:
            return parser(body)
        if arm == "LINUX":
            return parser(bootstrap_from_module(table))
        raise SystemExit(f"缺 {arm} 臂的 {table} 表：请先在对应平台上跑一次本脚本")

    local_ints, local_strs = probe_local() if LOCAL_ARM == "MACOS" else ([], [])
    ints: dict[str, list[tuple[str, int]]] = {}
    strs: dict[str, list[tuple[str, str]]] = {}
    for arm in ("LINUX", "MACOS"):
        if arm == LOCAL_ARM and LOCAL_ARM == "MACOS":
            ints[arm] = local_ints
            strs[arm] = local_strs
        else:
            ints[arm] = pick("INT", arm, parse_int_entries)
            strs[arm] = pick("STR", arm, parse_str_entries)
    if LOCAL_ARM == "MACOS" and not ints["LINUX"]:
        raise SystemExit("缺 Linux 臂：请先在 Linux 上跑一次本脚本")

    text = render(ints, strs)
    if check_only:
        current = OUT.read_text(encoding="utf-8") if OUT.exists() else ""
        if current != text:
            print(f"{OUT} 与本机探测结果不一致：请重跑本脚本")
            return 1
        print(f"{OUT} 与本机一致")
        return 0
    OUT.write_text(text, encoding="utf-8")
    print(
        f"写入 {OUT.relative_to(ROOT)}：整数常量 Linux {len(ints['LINUX'])}／"
        f"macOS {len(ints['MACOS'])}；字符串常量 Linux {len(strs['LINUX'])}／"
        f"macOS {len(strs['MACOS'])}（本次刷新 {LOCAL_ARM}）"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
