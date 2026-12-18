//! **`import` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `import_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：`execute`、`mounted_instance_dict`、`raise_builtin`、`read_file_through_fs`、`release`、`str_matches_public` ✓；
//! * `use` 块照抄原文件 ✓（`cargo fix` 随后删多余的 ✓），缺失项由自愈循环补 ✓。

include!("import.rs.part01.rs");
include!("import.rs.part02.rs");
