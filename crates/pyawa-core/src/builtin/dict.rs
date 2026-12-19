// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`dict` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `dict_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：`bound_dict`、`container_receiver`、`object_init_native` ✓；
//! * `use` 块照抄原文件 ✓（`cargo fix` 随后删多余的 ✓），缺失项由自愈循环补 ✓。

use crate::HotId;
use crate::builtin_objects::{DictObject, ListObject, SetObject, TupleObject};
use core::ptr::NonNull;
use crate::header::Header;
use crate::instance::Instance;
use crate::builtin_objects::{bound_dict, container_receiver};

mod update;
pub(crate) use update::*;
mod operations;
pub(crate) use operations::*;
pub use operations::{dict_getitem_native, dict_delitem_native, dict_eq_native, dict_setitem_native, dict_init_native, dict_fromkeys_native};
