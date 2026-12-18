//! **wasm-to-wasm JIT（spike）**：把 [`Plan`] 翻成一个独立的 wasm 模块。
//!
//! 生成物只做一件事：`run(locals_ptr: i32, kinds_ptr: i32, out_ptr: i32) -> i32`。
//! 它把宿主的线性内存当作影子数组：
//!
//! - `locals_ptr`：`i64` 载荷（每槽 8 字节，与 native 的 `execute.rs` 同口径）
//! - `kinds_ptr`：`u8` 种类字（`0=int／1=bool／2=未绑定`）
//! - `out_ptr`：返回值载荷（`i64`）
//!
//! 模块 `import env.memory`（就是解释器自己的线性内存），`export run`。执行语义与
//! [`crate::js_codegen`] 对齐：同一份 [`Analysis`]、同一套影子槽、任何守卫失败 `return 0`
//! 交回解释器（`G1`）。
//!
//! **spike 的范围**：只做整数循环需要的子集（局部/常量/加减/比较/条件跳转/返回/布尔）；
//! 其余指令在**编译期**拒绝（`UnsupportedInstruction`），整帧回落。位运算、移位、整除、
//! 乘法等后续再补。
//!
//! 模块结构（类型/导入/导出/局部）与指令流统一由 `wasm-encoder` 编码，
//! 不再手写 wasm 二进制；`CX-27` 的零依赖约束只约束核心 crate。

include!("wasm_codegen.rs.part01.rs");
include!("wasm_codegen.rs.part02.rs");
include!("wasm_codegen.rs.part03.rs");
include!("wasm_codegen.rs.part04.rs");
include!("wasm_codegen.rs.part05.rs");
include!("wasm_codegen.rs.part06.rs");
include!("wasm_codegen.rs.part07.rs");
include!("wasm_codegen.rs.part08.rs");
include!("wasm_codegen.rs.part09.rs");
include!("wasm_codegen.rs.part10.rs");
include!("wasm_codegen.rs.part11.rs");
include!("wasm_codegen.rs.part12.rs");
include!("wasm_codegen.rs.part13.rs");
include!("wasm_codegen.rs.part14.rs");
include!("wasm_codegen.rs.part15.rs");
include!("wasm_codegen.rs.part16.impl01.rs");
include!("wasm_codegen.rs.part16.impl02.rs");
include!("wasm_codegen.rs.part16.impl03.rs");
