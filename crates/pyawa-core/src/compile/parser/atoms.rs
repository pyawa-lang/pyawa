//! `parser` 的 `atoms` 域：原子表达式与后缀链（属性／调用／下标／切片）。
//!
//! 从单文件 `parser.rs` **原样搬来**；父模块 `pub(crate) use` 再导出。

use super::*;

mod part01;
mod part02;
pub(crate) use part01::*;
pub(crate) use part02::*;
