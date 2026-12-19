// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`str` 的方法面**（45 个原生函数 ✓）—— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `str_method_native` **不搬** ✓（它同时管 `bytes` 的名字 ✓，属"族之间的粘合层" ✓）；
//! * 依赖的 `bound_text`／`text_argument`／`text_prefixes` 仍留在 `builtin_objects.rs`（已放宽到 `pub(crate)` ✓）；
//! * `NativeFn` 的定义也在 `builtin_objects.rs:49` ✓（`pub type` ✓）⇒ 这里 import ✓。

use crate::HotId;
use core::ptr::NonNull;
use crate::builtin_objects::{bound_text, text_argument, text_prefixes, MethodObject};
use crate::executor::{
    attribute_lookup_with_getattr, format_value_with_spec, subscript_read, Attribute,
};
use crate::header::Header;
use crate::instance::Instance;

mod text;
pub(crate) use text::*;
mod methods;
pub(crate) use methods::*;
pub use methods::{str_maketrans_native};
mod formatting;
pub(crate) use formatting::*;

