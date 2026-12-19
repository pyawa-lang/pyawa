// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `_codecs` 模块（第 282 轮）：`codecs.py` 与 `encodings/*` 的**底座**。
//!
//! 为什么要有它：`codecs.py` 第 16 行就是 `from _codecs import *` ✓，少了它 `codecs` 直接
//! `SystemError: Failed to load the builtin codecs` ✗ —— 而 `encodings.*` 那一族 **124** 个模块
//! 全都压在它上面 ✓（`--ceiling` 诊断的**头一族** ✓）。
//!
//! **已落地（真实现）**：`register`／`lookup`／`register_error`／`lookup_error`（注册表本身 ✓）、
//! `ascii_encode`／`ascii_decode`、`latin_1_encode`／`latin_1_decode`、`utf_8_encode`／`utf_8_decode`、
//! `charmap_build`／`charmap_decode`／`charmap_encode` —— 错误处理的 `strict`／`ignore`／`replace`
//! 三条都接 ✓。
//!
//! **未落地（如实报未实现 ✓，不伪造）**：UTF-7／UTF-16／UTF-32 一族、`unicode_escape`／
//! `raw_unicode_escape`、`_codecs.encode`／`decode` 的**直接**入口、**自定义**错误处理器
//! （只认 `strict`／`ignore`／`replace` ✓）。
//! 名字**必须齐** ✓：`encodings/*.py` 在**类体**里就取 `codecs.utf_16_encode` 一类 ✓
//! ⇒ 它们必须在模块命名空间里存在（调用时报未实现 ✓ 才是 `CM-6` 的口径 ✓）。
//!
//! `CX-4`：本 crate 不碰平台 ✓。

use core::ptr::NonNull;
use pyawa_core::{ExecError, Header, Instance, NativeFn};

mod helpers;
pub(crate) use helpers::*;
pub use helpers::{NAME};
mod escape;
pub(crate) use escape::*;
pub use escape::{build};
