// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`_struct` 真实现**（第 725 轮 ✓；此前是"名字齐、调用报未接线"的占位 ✗）。
//!
//! 覆盖面：字节序／对齐前缀 `@ = < > !` ✓、格式字符 `x b B ? h H i I l L q Q n N e f d s p`
//! 与**重复计数**（`4s`／`3H` ✓）、模块级 `pack`／`pack_into`／`unpack`／`unpack_from`／
//! `iter_unpack`／`calcsize`／`_clearcache` ✓、`Struct` 类（`format`／`size` ＋ 同名方法 ✓）。
//!
//! **如实口径** ✗：
//! * `error` **就是 `ValueError`** ✓（不是独立子类 ✗ —— 本层还没有"按名字注册异常子类"的口子 ✓；
//!   `Lib/zipfile/__init__.py:212/597/612` 的 `except struct.error` 因此照样接得住 ✓）；
//! * 无符号 64 位超过 `i64` 上界的**取值**未接 ✗（`Q`／`L` 打包收 `i64` 范围 ✓）；
//! * `e`（半精度）未接 ✗ —— 按参照口径报 `bad char in struct format` ✓（不静默给错值 ✗）；
//! * `@` 的原生对齐按 **x86_64 Linux** 算 ✓（`l`／`L` ＝ 8 ✓、`n`／`N`／`P` ＝ 8 ✓）。

mod implementation;
pub use implementation::*;
