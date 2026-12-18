// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `compile` 的子模块（拆分自单文件时期，见 `AGENTS.md`）。

use super::*;

mod scan;
mod part01;
pub(crate) use part01::*;
mod part02;
pub(crate) use part02::*;
mod part03;
pub use part03::{PythonTokenKind, PythonToken, python_tokens};

