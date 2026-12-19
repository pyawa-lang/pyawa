// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `emitter` 的 `patterns` 域：赋值／解包／`match` 模式／推导式目标的发射辅助。

use super::*;

mod targets;
pub(crate) use targets::*;
mod pattern_tests;
mod unpacking;
mod comprehensions;
pub(crate) use comprehensions::*;
