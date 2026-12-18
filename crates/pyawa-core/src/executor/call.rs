// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`call` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `call_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：`attribute_lookup`、`bind_arguments`、`builtin_type`、`execute`、`function_closure`、`function_defaults`、`is_type_object`、`own_code`、`push`、`raise_builtin`、`release`、`value_into_raw` ✓；
//! * `use` 块照抄原文件 ✓（`cargo fix` 随后删多余的 ✓），缺失项由自愈循环补 ✓。

use crate::HotId;
use crate::executor::{attribute::attribute_lookup_swallowing, attribute_lookup, bind_arguments, builtin_type, execute, execute_with_jit_runner, own_code, raise_builtin, release, value_into_raw};
use crate::executor::Attribute;
use crate::builtin_objects::BuiltinFunctionObject;
use core::cell::Cell;
use crate::code::CodeObject;
use crate::executor::ExecError;
use crate::executor::ExecOutcome;
use crate::frame::Frame;
use crate::frame::CallCompletion as FrameCallCompletion;
use crate::frame::TextProtocol;
use crate::builtin_objects::FunctionObject;
use crate::builtin_objects::GeneratorObject;
use crate::header::Header;
use crate::instance::Instance;
use crate::builtin_objects::MethodObject;
use core::ptr::NonNull;
use crate::type_object::TypeObject;

mod type_call;
mod part01;
pub(crate) use part01::*;
pub use part01::{call_value};
mod part02;
pub(crate) use part02::*;
mod part03;
pub(crate) use part03::*;
pub use part03::{call_function_direct};

