//! `DESIGN-JIT` §4.4 的 v1 可编译谓词（`P1`–`P7`）。
//!
//! 这里**只判定**：每个函数都只读 `Instance`／`CodeObject`／`Frame` 的**公开面**，
//! 不碰 `pub(crate)`、不推断任何对象载荷布局（`OM-6`／§4.4 末尾那条）。

include!("predicate.rs.part01.rs");
include!("predicate.rs.part02.rs");
