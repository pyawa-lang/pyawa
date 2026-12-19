// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 本文件是 `builtin_objects` 的 `exceptions` 域：异常实例的载荷、属性面与 `OM-40` 遍历。
//!
//! 从单文件 `builtin_objects.rs` **原样搬来**（纯移动，逐行一致）；父模块 `pub use` 再导出
//! ⇒ `crate::builtin_objects::…` 的旧路径不变。外部的 `use` 清单在 `super::prelude`。

use crate::HotId;
use crate::TypeObject;
use super::prelude::*;
use super::*;

mod object;
pub(crate) use object::*;
pub use object::{ExceptionObject};
mod getattr;
pub(crate) use getattr::*;
pub use getattr::{exception_getattr};
