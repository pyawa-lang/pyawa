// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `pyawa` 命令行入口（最小版；`PLAN-milestones.md` 第 4 条第 ① 项）。
//!
//! ```text
//! pyawa <文件.py|文件.pyawa> [参数…]
//! pyawa check [--format=json] <文件…>     # 只编译不执行（LSP 线①；PLAN §10.1）
//! ```
//!
//! # 如实范围（**这是本版的边界，不是待办清单的省略**）
//!
//! - **能**：跑单个源文件、接收参数（**暂不暴露给脚本**，`sys` 未接线）、给退出码、
//!   报未捕获异常的类型／消息。
//! - **不能 `print`**：`CM-26` 要求 `print` 走 `sys.stdout → _io → fs` 域，**禁止**为手感临时绕开
//!   ⇒ 本版**不提供任何"打印"能力**；下面那句未捕获异常的诊断是**宿主侧**报错（与 `sys.stderr` 无关），
//!   落地 `sys`／`_io` 时会换成合规通道。
//! - **源文件经 `fs` 域读入**（`SPEC-capabilities.md` §9.1 的 `open`／`read`／`close`）——
//!   与后面 `print`／`site.py`（`IM-24`）／import 的 I/O（`IM-15`）走**同一条线**；
//!   本 crate 是平台集中点（`DESIGN.md` §7），真实实现见 [`pyawa_runtime::fs_posix`]。
//! - 退出码：`0` 成功；`1` 脚本异常／语法错；`2` 用法或宿主侧错误（读不到文件等）。
//! - 模式：`.pyawa` ⇒ `"pyawa"`（扩展模式）；其余 `.py` ⇒ `"python"`（纯 Python 模式，`IM-1`／`IM-3`）。

#![allow(unsafe_code)] // 按项开许可的替代：本文件全是 FFI 入口胶水（调用 `unsafe extern "C"`）

// **平台门控（`PLAN §12.23` 选项 A，2026-11-17）**：CLI 依赖真实能力域 provider；用
// `pyawa_runtime::{PlatformFs, PlatformClock, PlatformNet}` 类型别名做到**一份源码跨平台**
// （Unix ⇒ POSIX provider；Windows ⇒ Win32 provider）。wasm 不用 CLI（宿主入口是 ABI 导出，
// `§12.21` E3）⇒ 仍只对 wasm 目标隐藏。
#[cfg(not(target_family = "wasm"))]
#[path = "pyawa/host_cli.rs"]
mod host_cli;

/// **wasm 不用 CLI**：宿主入口是 ABI 导出（`PLAN §12.21` E3）；空 `main` 只为让 workspace 的
/// wasm 构建通过。
#[cfg(target_family = "wasm")]
fn main() {}


/// Unix 与 Windows 跑同一份 CLI（provider 由 `Platform*` 别名选平台实现，`PLAN §12.23`）。
#[cfg(not(target_family = "wasm"))]
fn main() {
    host_cli::run();
}
