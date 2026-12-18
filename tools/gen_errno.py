#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 baitang-bt
# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
"""从参照实现**探测** errno 的平台数据与异常映射，生成：

- `crates/pyawa-abi/src/platform_errno.rs`：**宿主平台**的 errno 数字（名字 → 值）
  （task-20 ✓ 表放 ABI crate：`pa_create` 是所有 ABI 宿主拿实例的唯一入口 ⇒ 在创建处注入；
  方向只能是 `pyawa-runtime → pyawa-abi`，反了成环 ✓）
- `crates/pyawa-stdlib/src/errno_map.rs`：errno **名字** → `OSError` 子类名（`CM-19` 的表）
- `crates/pyawa-stdlib/tests/fixture-errno-{linux,macos}.json`：对拍夹具

`CM-19` 要求映射表**必须**由本机参照实现探测导出（**禁止凭记忆手写**）；
`CM-20` 要求模块暴露**宿主平台**的数字、映射**按名字**匹配（**禁止**把某平台的数字
硬编码进映射）。因此本脚本不写死任何常数：名字、数字、别名、`errorcode` 与异常映射
全部现取。

**两臂**：errno 数字与名字集合都随平台（本机实测：Linux 独有 45 个名字、Darwin 独有 19 个、
同号仅 33、异号 56），一台机器探测不到另一个平台 ⇒ 每次只刷新**本机那一臂**，
另一臂从现有生成物里原样搬回来。用法::

    python3 tools/gen_errno.py           # 刷新本机那一臂
    python3 tools/gen_errno.py --check   # 只比对，不改文件
"""

from __future__ import annotations

import errno
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
ABI_OUT = ROOT / "crates/pyawa-abi/src/platform_errno.rs"
MAP_OUT = ROOT / "crates/pyawa-stdlib/src/errno_map.rs"
FIXTURE_DIR = ROOT / "crates/pyawa-stdlib/tests"

#: 本机对应哪一臂（臂名同时是生成物里的常量后缀与夹具文件名后缀）。
LOCAL_ARM = "macos" if sys.platform == "darwin" else "linux"
OTHER_ARM = "linux" if LOCAL_ARM == "macos" else "macos"
ARM_SUFFIX = {"linux": "LINUX", "macos": "MACOS"}
ARM_LABEL = {"linux": "Linux", "macos": "macOS（Darwin）"}

PAIR_INT = re.compile(r'\("([A-Za-z_][A-Za-z0-9_]*)",\s*(-?\d+)\)')
PAIR_STR = re.compile(r'\("([A-Za-z_][A-Za-z0-9_]*)",\s*"([^"]*)"\)')
INT_KEY_STR = re.compile(r'\((-?\d+),\s*"([^"]*)"\)')


def collect() -> tuple[list[tuple[str, int]], dict[int, str], list[tuple[str, str]]]:
    """探测：常量（名字, 值）、`errorcode`（值 → 规范名）、异常映射（名字 → 异常类名）。"""
    names = sorted(
        name
        for name in dir(errno)
        if not name.startswith("_") and name.startswith("E") and name.isupper()
    )
    constants = [(name, int(getattr(errno, name))) for name in names]
    # `errorcode` 的键是数字、值是**规范名**（别名里只留一个——留哪个由探测给出，不猜）
    errorcode = {int(key): str(value) for key, value in errno.errorcode.items()}
    # 异常映射：`OSError(errno, ...)` 由参照实现自己挑子类 ⇒ 直接问它，不抄表
    mapping = []
    for name, value in constants:
        try:
            cls = type(OSError(value, "probe")).__name__
        except Exception:  # pragma: no cover - 参照实现不会失败
            cls = "OSError"
        mapping.append((name, cls))
    return constants, errorcode, mapping


def block_of(text: str, const_name: str) -> str | None:
    """取出某个 `pub const 名字: &[...] = &[ … ];` 的方括号正文（找不到给 `None`）。"""
    pattern = re.compile(
        rf"pub const {const_name}: &\[[^\]]*\] = &\[\n(.*?)\n\];",
        re.S,
    )
    match = pattern.search(text)
    return match.group(1) if match else None


def saved_arm(path: pathlib.Path, const_name: str, legacy_name: str | None = None) -> str | None:
    """从现有生成物里搬回另一臂的正文（原样字符串，不重新解释）。

    `legacy_name` 是"分臂之前"的老常量名：首次在另一个平台上运行时，老文件只有一张
    （该平台探测出来的）表 ⇒ 它就是那一臂，直接当臂搬过来。
    """
    if not path.exists():
        return None
    text = path.read_text(encoding="utf-8")
    body = block_of(text, const_name)
    if body is None and legacy_name is not None:
        body = block_of(text, legacy_name)
    return body


def arm_lines(const_name: str, arm: str, entries: list[tuple[str, int]]) -> list[str]:
    lines = [
        f"/// {ARM_LABEL[arm]} 臂（在该平台上由 `tools/gen_errno.py` 探测参照实现生成）。",
        f"pub const {const_name}: &[(&str, i64)] = &[",
    ]
    lines += [f'    ("{name}", {value}),' for name, value in entries]
    lines.append("];")
    return lines


def emit_runtime(constants: list[tuple[str, int]]) -> str:
    lines = [
        "//! **宿主平台**的 `errno` 数字（由 `tools/gen_errno.py` 探测参照实现生成）。",
        "//!",
        "//! `CM-20`：`errno` 模块**必须**暴露宿主平台的数字，映射**按名字**匹配。",
        "//! 数字与名字集合都随平台（Linux 独有 45 个名字、Darwin 独有 19 个、同号仅 33、",
        "//! 异号 56）⇒ 生成物自带**两臂**：每次运行只刷新本机那一臂，另一臂原样保留。",
        "//! **禁止**手改本文件。",
        "",
    ]
    if LOCAL_ARM == "linux":
        lines += arm_lines("HOST_ERRNO_LINUX", "linux", constants)
        lines.append("")
        other = saved_arm(ABI_OUT, "HOST_ERRNO_MACOS")
        if other is None:
            raise SystemExit("缺 macOS 臂：请先在 macOS 上跑一次本脚本")
        lines += [
            "/// macOS（Darwin）臂（在 macOS 上由 `tools/gen_errno.py` 探测参照实现生成）。",
            "pub const HOST_ERRNO_MACOS: &[(&str, i64)] = &[",
            other,
            "];",
        ]
    else:
        other = saved_arm(ABI_OUT, "HOST_ERRNO_LINUX", legacy_name="HOST_ERRNO")
        if other is None:
            raise SystemExit("缺 Linux 臂：请先在 Linux 上跑一次本脚本")
        lines += [
            "/// Linux 臂（在 Linux 上由 `tools/gen_errno.py` 探测参照实现生成）。",
            "pub const HOST_ERRNO_LINUX: &[(&str, i64)] = &[",
            other,
            "];",
            "",
        ]
        lines += arm_lines("HOST_ERRNO_MACOS", "macos", constants)
    lines += [
        "",
        "/// 宿主平台的那一臂（`CM-20`）。",
        "///",
        "/// `pyawa-abi` 不在 `T-CX-4` 的扫描面里（那张表是**宿主**数据，本来就按平台），",
        "/// 这里用 `cfg!()` 只是为了把选择写在一处、不引平台 I/O。",
        "///",
        "/// 其它平台（Windows）沿用 Linux 臂：Winsock 错误码由 `net_windows.rs` 按**名字**翻译，",
        "/// 这张表只当兜底（本片不承诺 Windows 的 `errno` 数字面）。",
        'pub const HOST_ERRNO: &[(&str, i64)] = if cfg!(target_os = "macos") {',
        "    HOST_ERRNO_MACOS",
        "} else {",
        "    HOST_ERRNO_LINUX",
        "};",
        "",
    ]
    return "\n".join(lines)


def emit_map(
    constants: list[tuple[str, int]],
    errorcode: dict[int, str],
    mapping: list[tuple[str, str]],
) -> str:
    header = [
        "//! errno → `OSError` 子类的映射（由 `tools/gen_errno.py` 探测参照实现生成）。",
        "//!",
        "//! `CM-5`：机器错误 → 对应 Python 异常；`CM-19`：表**必须**由探测导出；",
        "//! `CM-20`：**按名字**匹配（数字随平台，禁止硬编码进映射）。",
        "//! 两臂的理由同 `platform_errno.rs`（名字集合与数字都随平台）。**禁止**手改本文件。",
        "",
    ]

    def arm_pair(arm: str, body_class: str | None, body_code: str | None) -> list[str]:
        return [
            f"/// {ARM_LABEL[arm]} 臂：errno **名字** → 异常类名（按名字排序）。",
            "/// 表外的 errno 一律落 `OSError`（`CM-19`）。",
            f"pub const ERRNO_TO_CLASS_{ARM_SUFFIX[arm]}: &[(&str, &str)] = &[",
            body_class,
            "];",
            "",
            f"/// {ARM_LABEL[arm]} 臂的 `errno.errorcode`（值 → 规范名；别名只留探测给出的那一个）。",
            f"pub const ERRNO_ERRORCODE_{ARM_SUFFIX[arm]}: &[(i64, &str)] = &[",
            body_code,
            "];",
        ]

    local_class = "\n".join(f'    ("{name}", "{cls}"),' for name, cls in mapping)
    local_code = "\n".join(
        f'    ({value}, "{name}"),' for value, name in sorted(errorcode.items())
    )
    other_class = saved_arm(
        MAP_OUT, f"ERRNO_TO_CLASS_{ARM_SUFFIX[OTHER_ARM]}", legacy_name="ERRNO_TO_CLASS"
    )
    other_code = saved_arm(
        MAP_OUT, f"ERRNO_ERRORCODE_{ARM_SUFFIX[OTHER_ARM]}", legacy_name="ERRNO_ERRORCODE"
    )

    lines = list(header)
    for arm in ("linux", "macos"):
        if arm == LOCAL_ARM:
            lines += arm_pair(arm, local_class, local_code)
        else:
            if other_class is None or other_code is None:
                raise SystemExit(f"缺 {arm} 臂：请先在对应平台上跑一次本脚本")
            lines += arm_pair(arm, other_class, other_code)
        lines.append("")
    lines += [
        "/// 宿主平台的那一臂（`CM-20`；选择方式同 `platform_errno.rs`）。",
        "/// 其它平台（Windows）沿用 Linux 臂（本片不承诺 Windows 的数字面）。",
        'pub const ERRNO_TO_CLASS: &[(&str, &str)] = if cfg!(target_os = "macos") {',
        "    ERRNO_TO_CLASS_MACOS",
        "} else {",
        "    ERRNO_TO_CLASS_LINUX",
        "};",
        "",
        "/// 宿主平台的 `errno.errorcode`（`CM-20`）。",
        'pub const ERRNO_ERRORCODE: &[(i64, &str)] = if cfg!(target_os = "macos") {',
        "    ERRNO_ERRORCODE_MACOS",
        "} else {",
        "    ERRNO_ERRORCODE_LINUX",
        "};",
        "",
    ]
    return "\n".join(lines)


def fixture_text(
    constants: list[tuple[str, int]],
    errorcode: dict[int, str],
    mapping: list[tuple[str, str]],
) -> str:
    return (
        json.dumps(
            {
                "constants": [{"name": n, "value": v} for n, v in constants],
                "errorcode": {str(k): v for k, v in sorted(errorcode.items())},
                "errno_to_class": [{"name": n, "class": c} for n, c in mapping],
            },
            ensure_ascii=False,
            indent=2,
            sort_keys=False,
        )
        + "\n"
    )


def main(argv: list[str]) -> int:
    check_only = "--check" in argv
    constants, errorcode, mapping = collect()
    outputs = {
        ABI_OUT: emit_runtime(constants),
        MAP_OUT: emit_map(constants, errorcode, mapping),
        FIXTURE_DIR / f"fixture-errno-{LOCAL_ARM}.json": fixture_text(
            constants, errorcode, mapping
        ),
    }
    if check_only:
        stale = [
            path
            for path, text in outputs.items()
            if not path.exists() or path.read_text(encoding="utf-8") != text
        ]
        if stale:
            print("与本机探测结果不一致：\n" + "\n".join(f"  {p}" for p in stale))
            return 1
        print("生成物与本机探测结果一致")
        return 0
    for path, text in outputs.items():
        path.write_text(text, encoding="utf-8")
    distinct = sorted({cls for _, cls in mapping})
    print(f"刷新 {LOCAL_ARM} 臂：常量 {len(constants)} 个；errorcode {len(errorcode)} 条；"
          f"异常类 {len(distinct)} 种")
    print("异常类：" + "、".join(distinct))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
