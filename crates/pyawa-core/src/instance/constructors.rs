// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Instance` 的构造器域方法（迭代器构造器为主 + 类型构造器；从 `instance.rs` 整体搬来，纯移动、零逻辑改动）。
//!
//! 第 169 轮正名：原 `setup.rs` 名字偏宽，内容以 `new_*_iterator` 一族为主。
//!
//! 子模块看得见父模块的私有字段 ⇒ `use super::*;` 即可 ✓。

use crate::HotId;
use super::*;

mod values;
pub use values::{mappingproxy_new};
mod mappingproxy;
pub use mappingproxy::{mappingproxy_repr, mappingproxy_getattr};
