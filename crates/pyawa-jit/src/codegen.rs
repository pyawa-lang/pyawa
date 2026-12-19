// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 解码好的 [`Plan`] → Cranelift IR → 机器码函数（`docs/DESIGN-JIT.md` §7）。
//!
//! **投机整帧、零副作用**：生成代码只在寄存器／影子数组里算，**从不写 `Frame`**
//! （不写 locals、不压值栈、不改 ip）。守卫失败一律 `return 0`（[`TAG_FALLBACK`]），
//! Rust 侧看到 0 就让解释器从 `ip = 0` 原样重跑（`ADR-006` 两态契约 + `G4`）。
//!
//! 影子数组布局（每个槽两份 `i64`）：
//!
//! | 数组 | 内容 |
//! |---|---|
//! | `locals` | 局部槽的**载荷** |
//! | `kinds` | 局部槽的**种类字**：`0`＝int，`1`＝bool，`2`＝**未绑定** |
//!
//! 操作数栈同理：每个槽在生成代码里是一对 `(载荷, 种类字)` 的 SSA 变量。种类字是**数据**
//! 而不是编译期常量——这样 `STORE_FAST` 存一个局部、`LOAD_FAST` 再读回来时，`bool` 与 `int`
//! 的身份不会在半路丢掉（`True` 与 `1` 在参照里是**不同对象**，返回时必须还原）。
//!
//! 循环回边会调一次 Rust 侧的不透明回调（唯一用途是问 `Instance::interrupted()`）；
//! 生成代码手里只有一个**不透明指针**，不碰 `Instance`／`Header` 的任何布局（`OM-6`）。

use std::collections::{HashMap, HashSet};

use cranelift::codegen::ir::{FuncRef, MemFlagsData, SigRef};
use cranelift::prelude::*;
use cranelift_frontend::{FunctionBuilder, Variable};
use pyawa_core::decode::Instruction;
use pyawa_core::opcode::{self, get_cmp_op, get_nb_ops};
use crate::analysis::Analysis;
use crate::predicate::{BlockReason, Plan};
use crate::call::{CALL_SCRATCH, TAG_BOOL, TAG_FALLBACK, TAG_INT, TAG_OBJECT};

/// 种类字：精确 `int`。
const KIND_INT: i64 = 0;
/// 种类字：`bool`。
const KIND_BOOL: i64 = 1;
/// 种类字：这个局部槽**还没绑定**（读它 ⇒ 回落，让解释器抛 `UnboundLocalError`）。
const KIND_UNBOUND: i64 = 2;
/// 种类字：对象句柄（载荷是 `NonNull<Header>` 的地址；只供 `LOAD_ATTR` 用）。
const KIND_OBJECT: i64 = 3;
/// 召唤协议里的 NULL 占位（`PUSH_NULL`；只用于尾调用栈形状）。
const KIND_NULL: i64 = 4;
/// 纯内建调用 token（载荷是 intrinsic id）。
const KIND_INTRINSIC: i64 = 5;


mod compile;
mod emit;
mod vars;

pub use compile::compile;
