//! 本文件是 `builtin_objects` 的 `scalars` 域：标量载荷与方法面（`None`／`bool`／`int`／`float`／`str`／`bytes`／`bytearray`，含 `object` 占位载荷）。
//!
//! 从单文件 `builtin_objects.rs` **原样搬来**（纯移动，逐行一致）；父模块 `pub use` 再导出
//! ⇒ `crate::builtin_objects::…` 的旧路径不变。外部的 `use` 清单在 `super::prelude`。

use crate::HotId;
use super::prelude::*;
use super::*;

mod part01;
mod part02;
pub use part01::*;
pub use part02::*;
