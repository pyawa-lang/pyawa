// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`TS-47` 的编译期一半**：静态赋值检查 ＋ `TS-48`（平台类型）＋ `TS-50`（类型收束）。
//!
//! 只在**扩展模式**（`.pyawa`，[`Mode::Extension`]）下由 [`compile`](super::compile) 调用；
//! 纯 Python 模式**根本不会进来**（`TS-5`：`.py` 的标注不产生任何检查、产物逐字节不变）。
//! 这里只做**静态视图**：不改任何发射，也不改运行期行为（运行期那半是 round 5 的
//! `CHECK_ASSIGNMENT`／`BC-65`）。
//!
//! # 口径（一处真相：`docs/SPEC-type-system.md`）
//!
//! - **`TS-47`**：变量被标注之后，赋给它的值**必须与标注相容**。本模块负责**编译期那半**——
//!   只报**能静态判定**的不符；判不出的**留给运行期**（`TS-47` ②，禁止静默通过）。
//! - **`TS-48`**：**未标注**的名字／形参、以及判不出的表达式 ⇒ **平台类型（Any）**，与一切
//!   相容；**禁止**为它们推断类型（`TS-2`）。`Any` 的来源只有"未标注"与"显式 `Any`"（`TS-16`）。
//! - **`TS-29`／`TS-40`**：非 `Any` 之间按**内建类型层次**判子类型（`bool ⊂ int`）；不做结构
//!   类型（协议）。层次表取 [`crate::builtin_types`]（`TS-41` 的同一份真相）。
//! - **`TS-50`**：按控制流收窄**已确知**的可空类型；只对名字（属性／下标不窄化），`assert` 不作
//!   依据；收窄只影响本模块的检查视图，**不改变**声明类型、发射与运行期行为。
//!
//! # 如实边界（本轮不做，别当成已支持）
//!
//! - **类体**不查（任务书：类体单独一轮）——`class C:` 里的标注与方法体整个跳过。
//! - 嵌套函数读**外层函数**的局部／形参不建模（只回退到模块表）⇒ 判不出的按 `Any` 放行。
//! - 函数**返回值**与形参的边界检查不在本模块（那是 `BC-23`…`BC-25` 的边界族，运行期／边界层）。
//! - RHS 只推断"一眼能判定"的字面量与**已标注名字**（`TS-47` ②：其余交给运行期）。
//! - 收窄只有 `TS-50` 明列的两种：`if x is None:`（该支必然走掉 ⇒ 其后收窄）与
//!   `if x is not None:`（分支内收窄；`else` 同理）。`isinstance`／`match`／`assert` 一律不窄化。

use super::symbols::block_terminates;
use super::*;
use crate::builtin_types::builtin_type;
use std::collections::{HashMap, HashSet};

mod types;
pub(crate) use types::*;
mod checker;
pub(crate) use checker::*;
mod unions;
pub(crate) use unions::*;

