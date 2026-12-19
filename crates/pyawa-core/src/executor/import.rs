// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`import` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `import_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：`execute`、`mounted_instance_dict`、`raise_builtin`、`read_file_through_fs`、`release`、`str_matches_public` ✓；
//! * `use` 块照抄原文件 ✓（`cargo fix` 随后删多余的 ✓），缺失项由自愈循环补 ✓。

use crate::HotId;
use crate::executor::{mounted_instance_dict, read_file_through_fs};
use crate::executor::Attribute;
use crate::executor::ExecError;
use crate::frame::Frame;
use crate::header::Header;
use crate::instance::Instance;
use core::ptr::NonNull;
use crate::builtin_objects::TupleObject;
use crate::executor::attribute::attribute_lookup;

mod part01;
pub(crate) use part01::*;
pub use part01::{exec_module_into_namespace, can_locate_through_bridge, set_frozen_modules_override, frozen_modules_override, locate_in_paths, import_through_bridge};
mod part02;
pub(crate) use part02::*;
pub use part02::{module_text};
