// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `itertools` 模块的第一个切片（契约 `docs/SPEC-c-modules.md` §5.2.6）。
//!
//! 本层先落地**无限迭代器**里最基础的一个：`count(start=0, step=1)`。
//!
//! - 语义照参照实现**实测**：`count()` ⇒ 0、1、2…；`count(1, 2)` ⇒ 1、3、5…；
//!   `count(step=-1)` ⇒ 0、−1、−2…；`iter(c) is c`（迭代器是它自己的迭代器）
//! - 用法错误的消息**逐条实测**：`count() takes at most 2 arguments (3 given)`、
//!   `count() got an unexpected keyword argument 'x'`、非数值 ⇒ `a number is required`
//! - **已知边界**（契约里写明）：①本层 `int` 是 `i64` ⇒ 越过 `i64` 时**如实报未接线**
//!   （参照实现是任意精度，口径未裁）；②起始值／步长只收整数，`count(0.5)` 那种浮点情形
//!   参照实现接受 ⇒ 本层**如实报未接线**，不静默按整数处理

use core::ptr::NonNull;
use pyawa_core::{ExecError, Header, Instance};

mod iterators;
pub(crate) use iterators::*;
pub use iterators::{NAME, DOC};
mod combinatorics;
pub use combinatorics::{build};
