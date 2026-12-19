// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `parser` 的 `atoms` 域：原子表达式与后缀链（属性／调用／下标／切片）。
//!
//! 从单文件 `parser.rs` **原样搬来**；父模块 `pub(crate) use` 再导出。

use super::*;

mod expressions;
pub(crate) use expressions::*;
mod groups;
pub(crate) use groups::*;
