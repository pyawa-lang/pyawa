// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `time` 模块（`SPEC-c-modules.md`；`clock` 域的第一个消费者 ✓）。
//!
//! **本段落地**（第 317 轮）：`time()`／`time_ns()`／`monotonic()`／`monotonic_ns()` ——
//! 全部**经 `clock` 域**取（`CX-4`：本 crate 不碰平台 ✓）。
//!
//! **round 16 补上日历／格式化面**：`localtime`（走 `clock` 域**表尾追加的** `localtime` 槽 ⇒
//! **真实时区**；槽缺失时退回纯 UTC 旧实现）／`gmtime`（纯 UTC）／`strftime`（provider 的 libc
//! `strftime`，C locale）／`asctime`／`ctime`（纯 Rust 的 C `asctime` 口径）／`mktime`（provider
//! 的 libc `mktime`）；`timezone`／`altzone`／`daylight`／`tzname` 在能问到 provider 时**据实**
//! 填（`tm_gmtoff`／`tm_zone`）。
//!
//! **如实登记的未接面** ✗（`CM-6`：未提供 ⇒ `ImportError`／未实现 ⇒ `NotImplementedError` ✓）：
//! `perf_counter*`／`process_time*`／`thread_time*`（要另外的钟 ✓）、
//! `struct_time` 类型（返回值仍是 9 元组，`.tm_year` 等属性不可用 ✗）、`strptime`（要解析器）、
//! `tzset`（没有时区库；`timezone` 一族只能取**当前**分区）、`daylight` 恒 0／`altzone == timezone`
//! （无 DST 第二偏移通道）。
//!
//! 动因：上限诊断里 `ModuleNotFoundError: No module named 'time'` × **54** 个模块是本层最大一族 ✓。

use core::ptr::NonNull;
use pyawa_core::{ExecError, Header, Instance, NativeFn};

mod clock;
pub(crate) use clock::*;
pub use clock::{NAME, build};
mod conversions;
pub(crate) use conversions::*;
