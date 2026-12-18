//! 本文件是 `builtin_objects` 的 `iterators` 域：迭代器／生成器／协程的载荷与推进（`ItState`／`count`／`generator`／`asend`）。
//!
//! 从单文件 `builtin_objects.rs` **原样搬来**（纯移动，逐行一致）；父模块 `pub use` 再导出
//! ⇒ `crate::builtin_objects::…` 的旧路径不变。外部的 `use` 清单在 `super::prelude`。

include!("iterators.rs.part01.rs");
include!("iterators.rs.part02.rs");
