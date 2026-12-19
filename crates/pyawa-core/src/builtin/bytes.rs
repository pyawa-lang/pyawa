// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`bytes` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `bytes_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：`starts_ends_with` ✓。

use core::ptr::NonNull;
use crate::builtin_objects::starts_ends_with;
use crate::header::Header;
use crate::instance::Instance;

mod methods;
pub(crate) use methods::*;
pub use methods::{bytes_fromhex_native, bytes_maketrans_native};
mod formatting;
pub(crate) use formatting::*;
