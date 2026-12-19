// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `posix` 模块（第 138 轮）：**最小面**。
//!
//! 现状：只给出名字空间与 `__all__`，让 `Lib/os.py` 的 `from posix import *` 能过
//! （`_get_exports_list` 优先读 `module.__all__` ✓）。**函数面（`open`／`stat`／`listdir`…）尚未落地** ✗
//! —— 它们按 `CM-8` **必须**走能力域（`fs` ✓），逐条随用例补 ✓。
//!
//! `CX-4`：本 crate 不碰平台 ⇒ 这里不 import 任何平台接口 ✓。

use core::ptr::NonNull;
use pyawa_capabilities::fs::open_flag;
use pyawa_core::{AttributeObject, Header, Instance};
use std::io::IsTerminal;
use crate::io_module::{fs_error_with_display};

mod part01;
pub(crate) use part01::*;
pub use part01::{NAME};
mod part02;
pub(crate) use part02::*;
mod part03;
pub(crate) use part03::*;
mod part04;
pub use part04::{build};

