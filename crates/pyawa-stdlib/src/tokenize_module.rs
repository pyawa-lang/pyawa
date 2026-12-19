// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `_tokenize` 模块（task-19 ✓）：**真词法器** ✓ —— `Lib/tokenize.py:37` 的裸 `import _tokenize` ✓、
//! `generate_tokens`／`tokenize` 全走它的 `TokenizerIter` ✓（3.14 已无纯 Python 回退 ✓）。
//!
//! **一处真相** ✓：扫描**不另写** ✗ —— 底层就是 `pyawa_core::python_tokens` ✓（即编译器的词法器 ✓），
//! 本模块只做**参照 `tokenize` 的投影** ✓：类别 ⇒ `token` 数字 ✓、物理行层（`COMMENT`／`NL` ✓）、
//! `NEWLINE` 的**一位宽尾** ✓、`INDENT` 的空白文本 ✓、`line` 字段 ✓、五元组打包 ✓。
//!
//! **如实范围** ✗（随后补 ✓）：**f-string 整段按 `STRING` 出** ✗（参照给
//! `FSTRING_START`／`FSTRING_MIDDLE`／`FSTRING_END` ✓）；**制表符缩进**照底层如实报未接线 ✓；
//! `encoding` 走 `decode_with_encoding` 的四档 ✓。

/// `Lib/token.py` 里的数字（**以 `token.py` 为准** ✓ —— 那是 Python 侧的一处真相 ✓）。
mod tok {
    pub const ENDMARKER: i64 = 0;
    pub const NAME: i64 = 1;
    pub const NUMBER: i64 = 2;
    pub const STRING: i64 = 3;
    pub const NEWLINE: i64 = 4;
    pub const INDENT: i64 = 5;
    pub const DEDENT: i64 = 6;
    pub const OP: i64 = 55;
    pub const FSTRING_START: i64 = 59;
    pub const FSTRING_MIDDLE: i64 = 60;
    pub const FSTRING_END: i64 = 61;
    pub const COMMENT: i64 = 65;
    pub const NL: i64 = 66;
}

use core::cell::Cell;
use core::ptr::NonNull;
use pyawa_core::{
    BuiltinFunctionObject, ExecError, Header, Instance, NativeFn, PythonTokenKind,
};

mod rows;
pub(crate) use rows::*;
pub use rows::{NAME};
mod tokenizer;
pub use tokenizer::{build};
