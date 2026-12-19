// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`iter` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `iter_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：（无） ✓；
//! * `use` 块照抄原文件 ✓（`cargo fix` 随后删多余的 ✓），缺失项由自愈循环补 ✓。
use crate::HotId;
use crate::builtin_objects::BoolObject;
use crate::builtin_objects::BytesObject;
use core::cell::Cell;
use crate::builtin_objects::DequeObject;
use crate::builtin_objects::DictObject;
use crate::executor::ExecError;
use crate::builtin_objects::FloatObject;
use crate::header::Header;
use crate::instance::Instance;
use crate::builtin_objects::IteratorObject;
use crate::builtin_objects::RangeObject;
use crate::builtin_objects::ListObject;
use core::ptr::NonNull;
use crate::builtin_objects::SetObject;
use crate::builtin_objects::TupleObject;
use crate::executor::arithmetic_public;
use crate::executor::call_value;
use crate::executor::is_iterator_type;
use crate::executor::iterator_type_for;
use crate::executor::raise_builtin;
use crate::executor::release;

mod iteration;
pub(crate) use iteration::*;
pub use iteration::{iter_value};
mod operations;
pub(crate) use operations::*;
pub use operations::{concat_public};
