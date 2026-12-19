// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`protocol` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `protocol_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：`line_at_offset`、`render_label`、`set_items_of`、`type_name_of` ✓；
//! * `use` 块照抄原文件 ✓（`cargo fix` 随后删多余的 ✓），缺失项由自愈循环补 ✓。

use crate::HotId;
use crate::executor::{line_at_offset, render_label, set_items_of, type_name_of};
use crate::executor::Attribute;
use crate::builtin_objects::AttributeObject;
use crate::code::CodeObject;
use crate::builtin_objects::DictObject;
use crate::executor::ExecError;
use crate::frame::Frame;
use crate::header::Header;
use crate::instance::Instance;
use crate::builtin_objects::ListObject;
use core::ptr::NonNull;
use core::cell::RefCell;
use crate::builtin_objects::TupleObject;
use crate::type_object::TypeObject;
use crate::executor::arithmetic_public;
use crate::executor::attribute_lookup;
use crate::executor::call_callable;
use crate::executor::call_object_method;
use crate::executor::concat_public;
use crate::executor::contains;
use crate::executor::is_type_object;
use crate::executor::opcode_of;
use crate::executor::raise_builtin;
use crate::executor::release;
use crate::executor::sequence_items;
use crate::executor::set_operation;
use crate::executor::subscript_get;
use crate::executor::unsupported_operand;
use crate::executor::values_equal_public;

mod part01;
pub(crate) use part01::*;
pub use part01::{mounted_instance_dict, instance_attribute_set, instance_attribute_delete, contains_public};
mod part02;
pub(crate) use part02::*;
pub use part02::{RichCompare, equality_compare_result, order_compare_result};
mod part03;
pub(crate) use part03::*;
pub use part03::{compare_public};
mod part04;
pub(crate) use part04::*;
pub use part04::{FUNCTION_ATTRIBUTE_DESCRIPTOR_TYPE, install_builtin_descriptors};

