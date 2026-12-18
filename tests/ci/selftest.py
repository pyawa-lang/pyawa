#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
"""tests/ci 的自检——证明每条检查**会红**。

`CONSTRAINTS.md` 的 `CX-15` 禁止用空实现充数。本脚本把仓库里的人读文档与 crate 源码
复制到临时目录，**逐条注入一处违规**，断言对应的检查确实失败；顺带确认干净副本上全绿。

用法::

    python3 tests/ci/selftest.py
"""

from __future__ import annotations

import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
from collections.abc import Callable

ROOT = pathlib.Path(__file__).resolve().parents[2]

#: 检查要读的文件（不含 `target/` 之类的构建产物）。
#:
#: **`NEXT.md`／`Cargo.toml` 必须带上**（`T-CX-14`／`T-CX-15`／`T-CX-18` 要读它们）；
#: `T-CX-15` 还要 `git cat-file` 解析 NEXT 的 HEAD 短哈希 ⇒ 副本里用**软链**指向真实 `.git`。
COPY = ("README.md", "AGENTS.md", "NEXT.md", "Cargo.toml", "docs", "agents-rules", "crates", "tests", "tools")

#: 外挂仪器（`M3-COVERAGE`）要读的对拍报告：小文件，直接复制（不复制整个 `target/`）。
COPY_FROM_TARGET = ("target/conformance/report.md", "target/conformance/self-check.md")

Mutation = Callable[[pathlib.Path], None]

def leak_a_layout_type(path: pathlib.Path) -> None:
    """往 stdlib 的实现里写一个**载荷布局类型名**（`CX-22`／`T-CX-13` 必须因此变红）。

    必须是**真代码里的类型名**：注释与字符串会被 `strip_rust` 去掉，塞在注释里应当**不**变红
    （那是 `CX-22` 明确允许的"提及"）。
    """
    path.write_text(
        path.read_text(encoding="utf-8")
        + "\n// `CX-22` 的注入用例：下面这行是真代码里的类型名，不是注释里的提及\n"
        + "const LEAKED_LAYOUT: Option<&pyawa_core::ListObject> = None;\n",
        encoding="utf-8",
    )


#: (期望变红的检查项, 相对路径, 注入方式)
CASES: tuple[tuple[str, str, Mutation], ...] = (
    (
        "T-CX-1",
        "docs/SPEC-object-model.md",
        # 故意拆开字符串：本文件也在 `CX-1` 的扫描面里，写成一个整体会把自己判成悬空引用
        lambda path: path.write_text(
            path.read_text(encoding="utf-8")
            + "\n悬空引用 `OM-" + "999`，另见 §13-" + "999。\n",
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-2",
        "README.md",
        lambda path: path.write_text(
            # 完成度计数与 SPEC-INDEX §1 对不上（不写死数字：份数会随文档集推进而变）
            re.sub(r"已写\s*\d+\s*份", "已写 99 份", path.read_text(encoding="utf-8")),
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-3",
        "crates/pyawa-core/src/lib.rs",
        lambda path: path.write_text(
            "static mut COUNTER: u32 = 0;\n" + path.read_text(encoding="utf-8"),
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-4",
        "crates/pyawa-core/src/lib.rs",
        lambda path: path.write_text(
            "use std::fs;\n" + path.read_text(encoding="utf-8"),
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-4",
        "crates/pyawa-stdlib/src/lib.rs",
        lambda path: path.write_text(
            # C 层模块 crate 也在 `CX-4` 的扫描面里（CONSTRAINTS.md §3.1）
            "use std::net;\n" + path.read_text(encoding="utf-8"),
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-5",
        "crates/pyawa-core/src/lib.rs",
        lambda path: path.write_text(
            "fn f() -> Rc<u8> { todo!() }\n" + path.read_text(encoding="utf-8"),
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-6",
        "tests/ci/README.md",
        lambda path: path.write_text(
            # 把标"不能"的约束写成"已实现"（CX-14 禁止）
            path.read_text(encoding="utf-8").replace(
                "| `CX-8` | 未实现 |", "| `CX-8` | 已实现 |"
            ),
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-7",
        "docs/SPEC-object-model.md",
        lambda path: path.write_text(
            # 把「尚未写出」节改名 ⇒ 该规格再也看不到自己的缺口（CX-17）
            path.read_text(encoding="utf-8").replace(
                "尚未写出（本规格自己缺的节）", "缺口清单"
            ),
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-1",
        "docs/CONSTRAINTS.md",
        lambda path: path.write_text(
            # 同一编号在同一 owner 文件里定义两次 ⇒ 重复定义
            path.read_text(encoding="utf-8").rstrip()
            + "\n\n- **CX-" + "13** 同号重复定义（自检注入）\n",
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-2",
        "crates/pyawa-stdlib/README.md",
        lambda path: path.write_text(
            # README 标的规格状态与 SPEC-INDEX §1 不符（CX-2 ②）
            path.read_text(encoding="utf-8").replace("（`CM-`，v0）", "（`CM-`，待写）"),
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-8",
        "tools/README.md",
        lambda path: path.write_text(
            # 文档引用了不存在的仓库内路径（CX-18）
            path.read_text(encoding="utf-8").rstrip()
            + "\n见 `crates/pyawa-core/src/not-there.rs`。\n",
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-9",
        "crates/pyawa-core/src/flags.rs",
        lambda path: path.write_text(
            # 位常量与 RESERVED_MASK 相交（CX-7 ①）
            path.read_text(encoding="utf-8").replace(
                "pub const FINALIZING: u32 = 1 << 3;", "pub const FINALIZING: u32 = 1 << 5;"
            ),
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-9",
        "crates/pyawa-core/src/flags.rs",
        lambda path: path.write_text(
            # 取值不可静态求值（CX-7 ①：引用了不存在的标识符）
            path.read_text(encoding="utf-8").replace(
                "pub const RESERVED_MASK: u32 = 0b1111 << 4;",
                "pub const RESERVED_MASK: u32 = 0b1111 << RESERVED_BITS;",
            ),
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-9",
        "crates/pyawa-core/src/lib.rs",
        lambda path: path.write_text(
            # RESERVED_MASK 的引用跑到白名单之外（CX-7 ②）
            "const _LEAK: u32 = flags::RESERVED_MASK;\n" + path.read_text(encoding="utf-8"),
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-11",
        "docs/SPEC-bytecode.md",
        lambda path: path.write_text(
            # 在「尚未写出」节里把**已决**的 `§13-15` 写成待定，且不带"已决／原先／关闭／不再是"
            # 这类历史说明词 ⇒ 假缺口（CX-20）
            path.read_text(encoding="utf-8").replace(
                "## 12. 尚未写出（本规格自己缺的节）",
                "## 12. 尚未写出（本规格自己缺的节）\n\n- 待定：`§13-15` 的取舍（注入用）",
                1,
            ),
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-10",
        "docs/SPEC-object-model.md",
        lambda path: path.write_text(
            # 抹掉一条**定义**（引用还在）⇒ 该族出现未解释缺号（CX-19）
            path.read_text(encoding="utf-8").replace(
                "- **OM-19**", "- **OM-19x**", 1
            ),
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-1",
        "docs/SPEC-INDEX.md",
        lambda path: path.write_text(
            # 把一份规格改回"待写"：它的编号立刻变成"未写规格"，未标注临时假设的引用必须报红
            # ——这正是当初硬编码 UNWRITTEN 造成 138 条假红的那类状态变化
            path.read_text(encoding="utf-8").replace("| `TS-` | v0 |", "| `TS-` | 待写 |"),
            encoding="utf-8",
        ),
    ),
    ("T-CX-13", "crates/pyawa-stdlib/src/sys_module.rs", leak_a_layout_type),
    (
        "T-CX-20",
        "crates/pyawa-core/src/executor/call.rs",
        # `CX-30`：core 四个模块里裸丢弃 `Result`（catch-all `Err(_) =>` 臂）⇒ `T-CX-20` 必须红。
        lambda path: path.write_text(
            path.read_text(encoding="utf-8")
            + "\n// `CX-30` 的自检注入：下面这个 catch-all 臂裸丢弃 `Result`（必须让 T-CX-20 变红）\n"
            + "fn cx30_injected(result: Result<(), ()>) {\n"
            + "    match result {\n"
            + "        Ok(()) => {}\n"
            + "        Err(_) => {}\n"
            + "    }\n"
            + "}\n",
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-19",
        "crates/pyawa-abi/include/pa.h",
        lambda path: path.write_text(
            # 头文件里声明一个规格从未提及的函数 ⇒ `pa.h ⊆ 规格` 破（CX-29）
            path.read_text(encoding="utf-8").rstrip()
            + "\n/* 自检注入：规格未提及的声明 ⇒ T-CX-19 必须红 */\n"
            + "int pa_self_test_unmentioned(pa_state *state);\n",
            encoding="utf-8",
        ),
    ),
    (
        "T-CX-19",
        "crates/pyawa-abi/include/pa_capabilities.h",
        lambda path: path.write_text(
            # 第二个头也必须被扫（A3 的"声明了但规格未提及 ⇒ 红"）
            path.read_text(encoding="utf-8").rstrip()
            + "\n/* 自检注入：第二头未在规格的声明 ⇒ T-CX-19 必须红 */\n"
            + "int pa_self_test_unmentioned_second_header(pa_state *state);\n",
            encoding="utf-8",
        ),
    ),
)


#: (期望**保持绿**的检查项, 相对路径, 注入方式)——用于"改进识别能力"这类改动：
#: 如果新写法没被认出来，被引用的编号就会变成悬空，检查随即变红。
def move_retired_definition_to_struck_bold(path: pathlib.Path) -> None:
    """把作废编号 `T-MS-1` 的定义从"编号表首列"搬到文末条目，并写成 `~~**ID**~~`。

    表格保持完整（否则会连带打断 T-MS-2…4 的定义，那是另一种错误）；
    搬完之后，只有认得"删除线套加粗"才会仍算定义。
    """
    text = path.read_text(encoding="utf-8")
    text = re.sub(
        r"^\| ~~`T-MS-1`~~ \| (.*) \|$",
        r"| （本行定义已移到文末） | \1 |",
        text,
        flags=re.MULTILINE,
    )
    text = text.rstrip() + "\n\n- ~~**`T-MS-1`**~~ 已作废（编号保留不复用；唯一定义处见 `docs/CONSTRAINTS.md` §5）。\n"
    path.write_text(text, encoding="utf-8")


def rewrite_reserved_mask_expansively(path: pathlib.Path) -> None:
    """把 `RESERVED_MASK` 换一种**同样可求值**的表达性写法。

    `CX-7` ① 明令禁止"为了迎合检查而把表达性写法改成不透明字面量"，所以这里反过来钉住：
    换个更啰嗦但同样可判定的写法，`T-CX-9` **必须**保持绿。
    """
    path.write_text(
        path.read_text(encoding="utf-8").replace(
            "pub const RESERVED_MASK: u32 = 0b1111 << 4;",
            "pub const RESERVED_MASK: u32 = (0b1 << 7) | (0b1 << 6) | (0b1 << 5) | (0b1 << 4);",
        ),
        encoding="utf-8",
    )


def mention_a_layout_type_in_a_comment(path: pathlib.Path) -> None:
    """把布局类型名写进**注释**（`CX-22`／`T-CX-13` 必须**保持绿**）。

    `CX-22` 约束的是"stdlib 不得**用**布局类型"，不是"不许提到它"——注释与字符串会被
    `strip_rust` 去掉，正是为了让说明性文字照样能写。
    """
    path.write_text(
        path.read_text(encoding="utf-8")
        + "\n// 说明：载荷布局（ListObject／DictObject 一族）不进 ABI（`OM-6`／`CX-22`）——提及不算违规\n",
        encoding="utf-8",
    )


GREEN_CASES: tuple[tuple[str, str, Mutation], ...] = (
    ("T-CX-1", "docs/PLAN-milestones.md", move_retired_definition_to_struck_bold),
    ("T-CX-9", "crates/pyawa-core/src/flags.rs", rewrite_reserved_mask_expansively),
    ("T-CX-13", "crates/pyawa-stdlib/src/sys_module.rs", mention_a_layout_type_in_a_comment),
)


def snapshot(destination: pathlib.Path) -> pathlib.Path:
    """把检查要读的文件复制一份，返回副本根目录。"""
    destination.mkdir(parents=True, exist_ok=True)
    for item in COPY:
        source = ROOT / item
        target = destination / item
        if source.is_dir():
            shutil.copytree(source, target)
        else:
            shutil.copy2(source, target)
    for relative in COPY_FROM_TARGET:
        source = ROOT / relative
        if not source.is_file():
            continue
        target = destination / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, target)
    # `T-CX-15` 要 `git cat-file -e <HEAD 短哈希>`：副本不是仓库 ⇒ 软链真实 `.git`
    # （只读用途；检查脚本不改仓库）。
    repository = ROOT / ".git"
    if repository.is_dir():
        (destination / ".git").symlink_to(repository, target_is_directory=True)
    return destination


def run_checker(root: pathlib.Path) -> dict[str, str]:
    """在副本里跑检查脚本，返回「检查项 → PASS／FAIL」。"""
    completed = subprocess.run(
        [sys.executable, "tests/ci/check.py"],
        cwd=root,
        capture_output=True,
        text=True,
        check=False,
    )
    statuses: dict[str, str] = {}
    for line in completed.stdout.splitlines():
        if line[:6] in ("[PASS]", "[FAIL]"):
            statuses[line.split()[1]] = line[1:5]
    return statuses


def main() -> int:
    failures: list[str] = []

    with tempfile.TemporaryDirectory(prefix="pyawa-ci-selftest-") as directory:
        workdir = pathlib.Path(directory)

        baseline = run_checker(snapshot(workdir / "baseline"))
        if not baseline:
            print("× 基线：检查脚本没输出任何检查项")
            return 1
        print("基线：" + " ".join(f"{k}={v}" for k, v in sorted(baseline.items())))
        for test_id, status in sorted(baseline.items()):
            if status != "PASS":
                failures.append(f"基线不干净：{test_id}={status}")

        for index, (test_id, relative, mutate) in enumerate(CASES):
            root = snapshot(workdir / f"case-{index}")
            mutate(root / relative)
            status = run_checker(root).get(test_id)
            verdict = "会红" if status == "FAIL" else f"没红（{status}）"
            print(f"注入违规 → {test_id}（{relative}）: {verdict}")
            if status != "FAIL":
                failures.append(f"{test_id} 注入违规后没有变红")

        for index, (test_id, relative, mutate) in enumerate(GREEN_CASES):
            root = snapshot(workdir / f"green-{index}")
            mutate(root / relative)
            status = run_checker(root).get(test_id)
            verdict = "保持绿" if status == "PASS" else f"意外变红（{status}）"
            print(f"识别用例 → {test_id}（{relative}）: {verdict}")
            if status != "PASS":
                failures.append(f"{test_id} 的识别用例意外变红")

    print()
    if failures:
        for failure in failures:
            print(f"× {failure}")
        return 1
    print(
        f"√ {len(CASES) + len(GREEN_CASES) + 1} 项断言通过："
        "干净副本全绿，每条检查都能变红，识别用例保持绿"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
