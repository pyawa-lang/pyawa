//! 本文件是 `builtin_objects` 的 `callables` 域：可调用对象与描述符（原生函数／`function`／`method`／`classmethod`／`staticmethod`／`property`／`attribute`／`weakref`）。
//!
//! 从单文件 `builtin_objects.rs` **原样搬来**（纯移动，逐行一致）；父模块 `pub use` 再导出
//! ⇒ `crate::builtin_objects::…` 的旧路径不变。外部的 `use` 清单在 `super::prelude`。

use crate::HotId;
use super::prelude::*;

mod part01;
mod part02;
pub use part01::*;
pub use part02::*;
