// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `fs` 域的真实机器实现（`DESIGN.md` §7：本 crate 是平台依赖的**集中点**）。
//!
//! - 形状来自 [`pyawa_capabilities::fs`]（`CP-12`：接口 crate 只含形状）；本文件是**真实实现**。
//! - 未实现的槽位**如实留 `None`**（`CP-3`：只有该操作未实现），绝不假装成功。
//! - 错误分两条通道（`CP-5`）：机器错误带 `errno`，未实现单独一态；本文件返回
//!   [`CapStatus::Machine`] ＋ 出参 `errno`，数值取自宿主平台的 `raw_os_error()`。
//!
//! `unsafe` 按**项**开许可（本 crate 的规矩：不许整文件放开）。

/// C 符号（`mkdir(2)`／`pipe(2)` 的 POSIX 名；本 crate 是平台集中点，`CX-4` 不扫它）。
#[allow(unsafe_code)]
mod sys {
    use core::ffi::{c_char, c_int};

    unsafe extern "C" {
        /// `mkdir(2)`：按 `mode`（**经平台 umask** ✓）建目录。
        pub fn mkdir(path: *const c_char, mode: u32) -> c_int;
        /// `pipe(2)`：造一个管道，两个新 fd 写进 `fds`（读端、写端）。
        pub fn pipe(fds: *mut c_int) -> c_int;
    }
}

use core::ffi::c_void;
use pyawa_capabilities::fs::{
    open_flag, whence, CapStatus, CpFsVtable, FileInfo, FileTimes, Handle,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

mod posix_fs;
pub(crate) use posix_fs::*;
pub use posix_fs::{PosixFs};
mod posix_vtable;
pub(crate) use posix_vtable::*;
pub use posix_vtable::{RestrictedFs};

