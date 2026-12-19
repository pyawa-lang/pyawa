// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 类创建：`LOAD_BUILD_CLASS` 压的 `__build_class__`（`OM-14` 的类创建钩子落点）。
//!
//! 实测的发射形状（`class C(Base): …`）：
//!
//! ```text
//! LOAD_BUILD_CLASS; PUSH_NULL; LOAD_CONST <类体 code>; MAKE_FUNCTION;
//! LOAD_CONST 'C'; LOAD_NAME Base; CALL 3; STORE_NAME C
//! ```
//!
//! 也就是说：**类体是一段"局部变量放在映射里"的代码**（`LOAD_NAME`／`STORE_NAME`），
//! `__build_class__` 拿到"类体函数 ＋ 名字 ＋ 基类"，跑完类体后建类型。
//!
//! **尚未接线**：`metaclass=`（非 `type` 的元类）、`__prepare__`、`__set_name__`
//! （要描述符）、`__mro_entries__`（`AB-37` 的宿主类型继承那一侧）。

use crate::HotId;
use core::cell::Cell;
use core::ptr::NonNull;
use crate::builtin_objects::{BuiltinFunctionObject, DictObject};
use crate::executor::{raise_builtin, ExecError};
use crate::instance::Instance;
use crate::type_object::TypeObject;
use crate::{Frame, Header, NativeFn};

mod native;
pub(crate) use native::*;
pub use native::{build_class_native, resolve_bases};
mod constructors;
pub(crate) use constructors::*;
pub use constructors::{build_class_from_parts, build_class_from_parts_with_keywords};
