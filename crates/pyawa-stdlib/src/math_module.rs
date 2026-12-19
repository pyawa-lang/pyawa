// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `math` 模块（`SPEC-c-modules.md`；第 336 轮）。
//!
//! **纯 Rust `f64`** ✓ —— 不碰平台、不碰能力域 ✓（`CX-4`：stdlib 只做绑定 ✓）。
//! 上限榜上 `ModuleNotFoundError: No module named 'math'` × 10 个模块的卡点 ✓；
//! 而 `Lib/` 里大量模块在**导入期**就取 `math` 的名字 ✓。
//!
//! **口径** ✓（照参照实测，逐条量过）：
//! * `floor`／`ceil`／`trunc` **返回 `int`** ✓（不是 `float` ✓）；
//! * 定义域错 ⇒ `ValueError: math domain error` ✓；`log(x, base)` 两实参 ✓；
//! * `gcd`／`lcm` 接受任意多个整数 ✓；`isqrt`／`factorial` 只接受非负整数 ✓
//!   （负数 ⇒ `ValueError` ✓，消息照参照 ✓）；
//! * `fsum`／`frexp`／`modf`／`ldexp`／`nextafter`／`ulp` 一类**本轮未落地** ✗
//!   （真撞上再补 ✓，按 `CM-6` 如实报缺失 ⇒ 属性不存在而不是给错值 ✓）。
//!
//! **本模块不做哈希／分类**：`isnan`／`isinf`／`isfinite` 按 `f64` 自带方法 ✓。

use std::cell::Cell;
use core::ptr::NonNull;
use pyawa_core::{ExecError, Header, Instance, NativeFn};

mod part01;
pub(crate) use part01::*;
pub use part01::{NAME, DOC};
mod part02;
pub use part02::{build};
