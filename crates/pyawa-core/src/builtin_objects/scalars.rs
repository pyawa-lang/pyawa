// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 本文件是 `builtin_objects` 的 `scalars` 域：标量载荷与方法面（`None`／`bool`／`int`／`float`／`str`／`bytes`／`bytearray`，含 `object` 占位载荷）。
//!
//! 从单文件 `builtin_objects.rs` **原样搬来**（纯移动，逐行一致）；父模块 `pub use` 再导出
//! ⇒ `crate::builtin_objects::…` 的旧路径不变。外部的 `use` 清单在 `super::prelude`。

use crate::HotId;
use super::prelude::*;
use super::*;

mod part01;
pub(crate) use part01::*;
pub use part01::{NoneObject, BoolObject, IntObject, PlainObject, FloatObject, StrRepr, StrObject, BytesObject, bytes_repr, bytes_str, bytes_new, bytes_getattr, BytearrayObject, bytearray_new, bytearray_repr, bytearray_getattr, str_method_native};
mod part02;
pub(crate) use part02::*;
pub use part02::{str_getattr};
