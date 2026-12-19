// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Instance` 的分配后处理/追踪/GC 邻接域方法（从 `instance.rs` 整体搬来，纯移动、零逻辑改动）。
//!
//! 子模块看得见父模块的私有字段 ⇒ `use super::*;` 即可 ✓。

use crate::HotId;
use super::*;

mod part03;
pub(crate) use part03::*;
mod part04;
mod part05;
mod part06;
mod part07_impl01;
mod part07_impl02;
mod part07_impl03;

