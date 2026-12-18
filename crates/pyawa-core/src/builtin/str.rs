//! **`str` 的方法面**（45 个原生函数 ✓）—— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `str_method_native` **不搬** ✓（它同时管 `bytes` 的名字 ✓，属"族之间的粘合层" ✓）；
//! * 依赖的 `bound_text`／`text_argument`／`text_prefixes` 仍留在 `builtin_objects.rs`（已放宽到 `pub(crate)` ✓）；
//! * `NativeFn` 的定义也在 `builtin_objects.rs:49` ✓（`pub type` ✓）⇒ 这里 import ✓。

include!("str.rs.part01.rs");
include!("str.rs.part02.rs");
include!("str.rs.part03.rs");
