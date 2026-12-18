//! **`runtime` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `runtime_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：`advance_iterator`、`ascii_escape`、`float_digits`、`integer_digits`、`localsplus_name`、`new_exception`、`pad_number`、`pad_text`、`release` ✓；
//! * `use` 块照抄原文件 ✓（`cargo fix` 随后删多余的 ✓），缺失项由自愈循环补 ✓。

include!("runtime.rs.part01.rs");
include!("runtime.rs.part02.rs");
