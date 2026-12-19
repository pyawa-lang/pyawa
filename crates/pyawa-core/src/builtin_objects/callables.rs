// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 本文件是 `builtin_objects` 的 `callables` 域：可调用对象与描述符（原生函数／`function`／`method`／`classmethod`／`staticmethod`／`property`／`attribute`／`weakref`）。
//!
//! 从单文件 `builtin_objects.rs` **原样搬来**（纯移动，逐行一致）；父模块 `pub use` 再导出
//! ⇒ `crate::builtin_objects::…` 的旧路径不变。外部的 `use` 清单在 `super::prelude`。

use crate::HotId;
use super::prelude::*;

mod descriptors;
pub(crate) use descriptors::*;
pub use descriptors::{NativeFn, BuiltinFunctionObject, MethodObject, AttributeObject, FunctionObject, classmethod_new, new_classmethod, staticmethod_descriptor_get, classmethod_descriptor_get, builtin_function_getattr, free_fixed_layout, python_level_finalize, ClassMethodObject, classmethod_getattr, method_getattr, staticmethod_getattr, WeakTarget, WeakRefObject};
mod weakrefs;
pub(crate) use weakrefs::*;
pub use weakrefs::{weakref_target, weakref_hash_state, weakref_store_hash, weakref_key_hash_state, weakref_store_key_hash, weakref_state, type_call, weakref_new, weakref_dunder_new, PropertyObject, StaticMethodObject, staticmethod_new, NullObject};
