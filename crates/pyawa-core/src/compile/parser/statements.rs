// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `parser` 的 `statements` 域：语句序列／块／`if` 链与语句收尾。
//!
//! 从单文件 `parser.rs` **原样搬来**；父模块 `pub(crate) use` 再导出。

use super::*;

mod statements;
pub(crate) use statements::*;
mod compound;
pub(crate) use compound::*;
mod simple;
pub(crate) use simple::*;
mod targets;
pub(crate) use targets::*;
mod builders;
pub(crate) use builders::*;

