// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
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

use pyawa_core::decode::Instruction;
use pyawa_core::opcode::{get_cmp_op, get_nb_ops, opname};
use wasm_encoder::{
    BlockType, CodeSection, ExportKind, ExportSection, Function, FunctionSection, ImportSection,
    MemArg, MemoryType, Module, TypeSection, ValType,
};
use wasm_encoder::Instruction as WasmInstruction;
use crate::analysis::{analyze, Analysis};
use crate::call::CALL_SCRATCH;
use crate::predicate::{BlockReason, Plan};

const KIND_INT: i32 = 0;
const KIND_BOOL: i32 = 1;
const KIND_UNBOUND: i32 = 2;
/// 对象句柄（只供 `LOAD_ATTR` 用）。
const KIND_OBJECT: i32 = 3;
/// 召唤协议 NULL 占位（`PUSH_NULL`）。
const KIND_NULL: i32 = 4;
/// 纯内建调用 token。
const KIND_INTRINSIC: i32 = 5;


mod emitter;

pub(crate) use emitter::emit;
