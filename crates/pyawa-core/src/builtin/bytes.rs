//! **`bytes` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `bytes_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：`starts_ends_with` ✓。

include!("bytes.rs.part01.rs");
include!("bytes.rs.part02.rs");
