// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **迭代器推进** —— 从 `format.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! 为什么单独成文件：`advance_iterator` 是**迭代器协议**的推进（内建迭代器 ＋ `__next__` 通道 ＋
//! itertools 状态机），与 `format` 族无关；先前它随 format 族一起落在 `format.rs` ⇒ 文件职责错位
//! （`format.rs` 1358 行里 1024 行是它）。调用方仍走 `crate::executor::advance_iterator`
//! （父模块 `pub(crate) use` 再导出）✓。
//!
//! **round 294 追加**（独立旧 bug 修，不是上面的"原样搬来"口径）：`next()` 内建改用
//! [`next_value`] —— 耗尽时把 `__next__` 抛的 `StopIteration` **原样**抛回（生成器 `return x`
//! 的 `.value` 就是 `x`），而 `for` 循环仍走 [`advance_iterator`]（不需要结束值，行为不变）。

use crate::executor::*;
use crate::HotId;
use crate::header::Header;
use crate::instance::Instance;
use crate::IteratorObject;
use crate::TupleObject;
use core::ptr::NonNull;

mod chain;
pub(crate) use chain::*;
mod next;
pub(crate) use next::*;
pub use next::{next_value};
mod combinatorics;
pub(crate) use combinatorics::*;
mod adapters;
pub(crate) use adapters::*;

