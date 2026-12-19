// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`runtime` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `runtime_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：`advance_iterator`、`ascii_escape`、`float_digits`、`integer_digits`、`localsplus_name`、`new_exception`、`pad_number`、`pad_text`、`release` ✓；
//! * `use` 块照抄原文件 ✓（`cargo fix` 随后删多余的 ✓），缺失项由自愈循环补 ✓。

use crate::HotId;
use crate::executor::{advance_iterator, ascii_escape, float_digits, integer_digits, localsplus_name, new_exception, pad_number, pad_text, release};
use crate::executor::ExecError;
use crate::frame::Frame;
use crate::header::Header;
use crate::instance::Instance;
use core::ptr::NonNull;
use crate::type_object::TypeObject;
use crate::value::Value;
use crate::executor::ctrls::exception_type;
use crate::opcode;

mod helpers;
pub(crate) use helpers::*;
pub use helpers::{advance, raise_builtin_with_args_public, ExitDisposition, uncaught_system_exit};
mod errors;
pub(crate) use errors::*;
