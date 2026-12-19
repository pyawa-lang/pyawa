// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 本文件是 `builtin_objects` 的 `iterators` 域：迭代器／生成器／协程的载荷与推进（`ItState`／`count`／`generator`／`asend`）。
//!
//! 从单文件 `builtin_objects.rs` **原样搬来**（纯移动，逐行一致）；父模块 `pub use` 再导出
//! ⇒ `crate::builtin_objects::…` 的旧路径不变。外部的 `use` 清单在 `super::prelude`。

use crate::HotId;
use super::prelude::*;
use super::*;

mod state;
pub(crate) use state::*;
pub use state::{GeneratorObject, AsendObject, IteratorObject, ItStateKind, ItStateObject, CountIteratorObject, coroutine_repr, async_generator_repr};
mod getattr;
pub(crate) use getattr::*;
pub use getattr::{iterator_getattr, range_iterator_getattr, callable_iterator_getattr, cache_builtin_iterator_function, SequenceIteratorObject, CallableIteratorObject};
