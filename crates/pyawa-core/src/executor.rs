// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 执行器：`SPEC-bytecode.md` §10 的**起步指令集**（`BC-49`）。
//!
//! **本片覆盖到哪**（其余一律返回 [`ExecError::NotImplemented`]，**不静默跳过**）：
//!
//! - 常量与局部：`RESUME`、`NOP`、`LOAD_CONST`、`LOAD_FAST`、`LOAD_FAST_CHECK`、
//!   `STORE_FAST`、`DELETE_FAST`、`POP_TOP`
//! - 运算符：`BINARY_OP`（只做整数能做的几项，见下）、`UNARY_NEGATIVE`、`UNARY_NOT`、
//!   `UNARY_INVERT`、`TO_BOOL`、`COMPARE_OP`（六元组，顺序取自 `opcode.cmp_op`）、`IS_OP`
//! - 控制流：`JUMP_FORWARD`、`JUMP_BACKWARD`、`JUMP_BACKWARD_NO_INTERRUPT`、
//!   `POP_JUMP_IF_TRUE`／`_FALSE`／`_NONE`／`_NOT_NONE`（目标按 **`BC-55`** 算）
//! - 返回：`RETURN_VALUE`
//!
//! **尚未接线**：`FOR_ITER`（要迭代器协议）、调用、容器、属性与下标、异常、生成器。
//!
//! **一处临时口径**（`OM-11` 的槽位接线后应改走协议）：判定"这是不是整数"按**类型身份**，
//! 不走协议。`TS-40` 的 `bool ⊂ int` **已接线**：`True + 1` 算 2、`-True` 算 −1
//! （两种载荷分开读，布局不同，不能互相强转）。
//!
//! 整数的**值域**：**任意精度**（`TS-45`／`P1-11` 已落地）——单例表只决定"内联还是分配"，
//! **不是**值域。历史上这里有"结果必须落在单例区间内"的说法，已随 `P1-11` 作废。

pub mod subscript;
pub mod call;
pub mod arithmetic;
pub mod attribute;
pub mod import;
pub mod message;
pub mod values;
pub mod ctrls;
pub mod runtime;
pub mod format;
pub mod print_plan;
pub mod quickening;
pub mod iter;
pub mod iter_advance;
pub mod protocol;
#[path = "executor/steps/step_misc.rs"]
pub mod step_misc;
#[path = "executor/steps/step_checks.rs"]
pub mod step_checks;
#[path = "executor/steps/step_names.rs"]
pub mod step_names;
#[path = "executor/steps/step_locals.rs"]
pub mod step_locals;
#[path = "executor/steps/step_operators.rs"]
pub mod step_operators;
#[path = "executor/steps/step_jumps.rs"]
pub mod step_jumps;
#[path = "executor/steps/step_containers.rs"]
pub mod step_containers;
#[path = "executor/steps/step_iterators.rs"]
pub mod step_iterators;
#[path = "executor/steps/step_calls.rs"]
pub mod step_calls;
#[path = "executor/steps/step_match.rs"]
pub mod step_match;
#[path = "executor/steps/step_format.rs"]
pub mod step_format;
#[path = "executor/steps/step_exceptions.rs"]
pub mod step_exceptions;
#[path = "executor/steps/step_imports.rs"]
pub mod step_imports;
#[path = "executor/steps/step_attributes.rs"]
pub mod step_attributes;
#[path = "executor/steps/step_generators.rs"]
pub mod step_generators;

pub use crate::executor::subscript::*;
pub use crate::executor::call::*;
pub use crate::executor::arithmetic::*;
pub use crate::executor::attribute::*;
pub use crate::executor::import::*;
pub use crate::executor::values::*;
pub use crate::executor::runtime::*;
pub use crate::executor::iter::*;
pub use crate::executor::protocol::*;
mod outcome;
pub(crate) use outcome::*;
pub use outcome::{ExecOutcome, ExecError, truthiness_public, unary_public};
mod helpers;
pub(crate) use helpers::*;
pub use helpers::{exception_uncaught_text, raise_object_public};
mod generators;
pub(crate) use generators::*;
mod dispatch;
pub(crate) use dispatch::*;
pub use dispatch::{execute, execute_with_jit_runner};
mod native_dispatch;
pub(crate) use native_dispatch::*;
mod execution;
pub(crate) use execution::*;

