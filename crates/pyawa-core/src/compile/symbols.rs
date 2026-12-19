// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `compile` 的子模块（拆分自单文件时期，见 `AGENTS.md`）。

use super::*;

mod bindings;
pub(crate) use bindings::*;
mod lambda;
pub(crate) use lambda::*;
mod locals;
pub(crate) use locals::*;
mod patterns;
pub(crate) use patterns::*;
mod walrus;
pub(crate) use walrus::*;

