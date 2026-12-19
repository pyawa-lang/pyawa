// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`attribute` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `attribute_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：`advance`、`builtin_type`、`exception_type`、`instance_attribute_set`、`instance_attributes`、`is_type_object`、`mounted_instance_dict`、`raise_builtin`、`release`、`str_matches_public`、`super_lookup` ✓；
//! * `use` 块照抄原文件 ✓（`cargo fix` 随后删多余的 ✓），缺失项由自愈循环补 ✓。

use crate::HotId;
use crate::executor::{instance_attribute_set, instance_attributes, mounted_instance_dict, raise_builtin, super_lookup};
use crate::executor::Attribute;
use crate::executor::ExecError;
use crate::header::Header;
use crate::instance::Instance;
use crate::builtin_objects::MethodObject;
use core::ptr::NonNull;

mod type_ops;
pub(crate) use type_ops::*;
pub use type_ops::{attribute_read, attribute_optional, attribute_write};
mod lookup;
pub(crate) use lookup::*;
