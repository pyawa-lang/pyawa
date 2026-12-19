// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `executor` 的 `step_calls` 域：调用、内建内联调用与函数对象。
//!
//! 从 `execute` 的分派臂**原样搬来**；由 `executor.rs` 的分派按 opcode 组调用。

use crate::HotId;
use super::*;

#[path = "step_calls/dispatch.rs"]
mod dispatch;
pub(crate) use dispatch::*;
#[path = "step_calls/intrinsics.rs"]
mod intrinsics;
pub(crate) use intrinsics::*;
