//! 本文件是 `builtin_objects` 的 `type_runtime` 域：类型／帧／内建迭代器构造器（`type.__new__`／`super`／`sys._getframe`／`zip`／`map` 一族）。
//!
//! 从单文件 `builtin_objects.rs` **原样搬来**（纯移动，逐行一致）；父模块 `pub use` 再导出
//! ⇒ `crate::builtin_objects::…` 的旧路径不变。外部的 `use` 清单在 `super::prelude`。

include!("type_runtime.rs.part01.rs");
include!("type_runtime.rs.part02.rs");
