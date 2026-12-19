// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `DESIGN-JIT` §4.4 的 v1 可编译谓词（`P1`–`P7`）。
//!
//! 这里**只判定**：每个函数都只读 `Instance`／`CodeObject`／`Frame` 的**公开面**，
//! 不碰 `pub(crate)`、不推断任何对象载荷布局（`OM-6`／§4.4 末尾那条）。

mod plan;
mod types;

pub use plan::*;
pub use types::*;
