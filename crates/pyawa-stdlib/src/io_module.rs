// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `_io` 模块（第 194 轮起步，第 288 轮补到"`Lib/io.py` 能 import"的面）。
//!
//! `Lib/importlib/_bootstrap_external.py`（`import _io`）与 `Lib/site.py`（`import _io as io`）都要
//! **先导入成功**；`Lib/io.py` 是 M3 那一族（`io.DEFAULT_BUFFER_SIZE` ⇒ 上游 **45** 个模块 ✓）的**头**。
//!
//! **本层给什么** ✓（口径 `CM-6`：名字齐、真做不了的**调用时如实报未实现** ✗）：
//! - **常量**：`DEFAULT_BUFFER_SIZE`（`8192` ✓ 参照实测 ✓）；
//! - **异常**：`BlockingIOError`（内建表里就有 ✓）、`UnsupportedOperation`（**如实说** ✗：
//!   参照是 `OSError`＋`ValueError` 的子类 ✓，本层先**指向 `OSError`** ✓ —— 比"名字没有"强 ✓、
//!   比"另造一个异常类型"省 ✓，随后按 `P3-14` 补真类型 ✓）；
//! - **类型**：`_IOBase`／`_RawIOBase`／`_BufferedIOBase`／`_TextIOBase` 与 `FileIO`／`BytesIO`／
//!   `StringIO`／`BufferedReader`／`BufferedWriter`／`BufferedRWPair`／`BufferedRandom`／
//!   `IncrementalNewlineDecoder` —— **占位类型** ✓（能当基类、能 `isinstance` ✓，
//!   实例化按"不能创建实例"报错 ✓）；`TextIOWrapper` 用**真的那个**（`sys.stdout` 那类文本流的类型 ✓）；
//! - **函数**：`open`／`open_code`／`text_encoding` —— 名字齐 ✓、调用时**如实报未实现** ✗
//!   （真文件读写按 `CM-8` 必须走 `fs` 能力域 ✓）。
//!
//! `CX-4`：本 crate 不碰平台 ⇒ 这里不 import 任何平台接口 ✓。

use core::cell::Cell;
use core::ptr::NonNull;
use pyawa_core::{BuiltinFunctionObject, ExecError, Header, Instance, NativeFn};
use pyawa_capabilities::fs::open_flag;
use crate::_io_module::TEXT_WRAPPER;

mod part01;
pub(crate) use part01::*;
pub use part01::{NAME, DOC, build};
mod part02;
pub(crate) use part02::*;
mod part03;
pub(crate) use part03::*;
pub use part03::{open_native};
mod part04;
pub(crate) use part04::*;
mod part05;
pub(crate) use part05::*;

