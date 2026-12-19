// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Windows `fs` 域的真实机器实现（`PLAN §12.20` W3）。
//!
//! - 形状来自 [`pyawa_capabilities::fs`]（`CP-12`：接口 crate 只含形状）；本文件是**真实实现**，
//!   与 `fs_posix.rs` 逐槽位同语义（签名／出参协议／`errno_out`／`CapStatus::Machine` 全照抄）。
//! - **`CP-21` 的判定在 VM**（`crates/pyawa-core/src/instance/path.rs`）：provider 拿到的名字**已经**
//!   是夹根后的 guest 绝对名（无越界 `..`、无未解析的逃逸链接）⇒ 本文件**只做 guest → 宿主映射**，
//!   绝不再次解释 `..`／绝对性。
//! - 错误分两条通道（`CP-5`）：机器错误走 [`CapStatus::Machine`] ＋ `errno_out`；未实现的槽位
//!   **如实** `None`（`CP-3`）。
//!
//! # guest → 宿主路径映射
//!
//! guest 空间用 `/` 分层（Windows 上 cwd 初值形如 `/C:/Users/x`；见 `path.rs` 的
//! `is_path_separator`）。输入字节按 UTF-8 损失转换（`from_utf8_lossy`；Windows 宿主路径是
//! UTF-16，guest 侧本来就是 UTF-8），`\` 等价于 `/`，然后：
//!
//! 1. 去掉前导 `/`；
//! 2. 剩下部分以 `X:`（盘符）开头 ⇒ 宿主路径 ＝ 把 `/` 换回 `\` 的该串；
//! 3. 否则 ⇒ 宿主路径 ＝ **当前盘的根**（`std::env::current_dir()` 的首段，如 `C:`，用
//!    [`OnceLock`] 缓存）＋ `\` ＋ 该串；空串 ⇒ 当前盘根。取不到当前盘根 ⇒ `EACCES` 形状的
//!    机器错误。
//!
//! `readlink` 出参做**近似逆映射**：绝对宿主目标 `C:\a\b` ⇒ guest `/C:/a/b`（VM 的解析器据此
//! 把它当绝对目标从 `/` 重来）；相对目标**原样**返回（相对链接所在目录，POSIX 语义）。
//! `symlink` 的**相对**目标同样原样保留（`fs_posix` 的 `path_of` 也不把目标绝对化）。
//!
//! # 错误码映射
//!
//! `std::io::Error::raw_os_error()` 在 Windows 上是 **Win32 错误码**，不是 POSIX `errno`；本文件
//! 按 `CM-20` 的口径把它映射成 `pyawa_abi::platform_errno::HOST_ERRNO` 表里**同名的 POSIX
//! `errno` 数值**（表的唯一真相在 `pyawa-abi`，这里只按名字查）。
//!
//! # 如实边界（不假装完成）
//!
//! 1. **`pipe` 给 `None`**（`CP-3`）：Windows 匿名管道属后续轮次；只有该操作未实现，同域其余
//!    槽位不受影响。`CP-5` 禁止把它编码成某个 `errno`。
//! 2. **目录句柄 → 路径**：`listdir` 的 ABI 收**句柄**，而 `fs_posix` 用 `/proc/self/fd/<fd>`
//!    把句柄变回名字；Windows 的 `std` **没有**公开的"句柄 → 路径"面 ⇒ 本实现在 `open` 认出
//!    目录时把宿主名字记在 [`WindowsFs::dir_paths`]，`listdir` 用 `std::fs::read_dir` 重新枚举
//!    （读的是**调用时**的目录内容，语义与 `fs_posix` 一致）。这是对"句柄表只有 `files`"这一
//!    形状的**必要追加**：换成 `GetFinalPathNameByHandleW` 一类 Win32 FFI 可以省掉这份状态，
//!    但那需要在本 crate 里再开一段 kernel32 FFI（`std` 之外），故先按纯 `std` 实现。
//! 3. **`mode`**：Windows 没有 POSIX 权限位。`stat`／`fstat` 报 `S_IFREG | 0o644`（文件）／
//!    `S_IFDIR | 0o755`（目录）——**带类型位**，与 `fs_posix` 直接报宿主 `st_mode`（含类型位）的
//!    口径对齐：stdlib 的 `genericpath.isdir` 走 `stat.S_ISDIR(st.st_mode)`（`Lib/genericpath.py:54`），
//!    缺 `S_IFDIR` 会让 `os.path.isdir` 全假。`mkdir`／`open` 的 `mode` 参数在 Windows 上忽略
//!    （`chmod` 才把"写位 → 只读属性"落下来）。
//! 4. **`chmod`**：只映射"写位 → 只读属性"（`mode & 0o222 == 0` ⇒ readonly），其余位忽略。
//! 5. **`utime`／`lutime`／`utime_ns`**：`File::set_times`（`std::fs::FileTimes`）。写属性需要
//!    `FILE_WRITE_ATTRIBUTES` ⇒ 用 `OpenOptionsExt::access_mode` 打开（`lu` 版另加
//!    `FILE_FLAG_OPEN_REPARSE_POINT` 拿到链接自身）。
//! 6. **`symlink`**：只有 `symlink_file`（`CpFsVtable` 的 `symlink` 槽不带
//!    `target_is_directory`）⇒ 目录链接留 W5／W6。建链接需要特权／开发者模式；失败按机器错误
//!    原样回报（不吞错）。
//! 7. **非 UTF-8 名字**：`from_utf8_lossy`／`to_string_lossy` 会替换非法字节（Windows 宿主名是
//!    UTF-16，无法无损往返任意字节串）；guest 侧本来就是 UTF-8，正常路径零损失。
//!
//! `unsafe` 按**项**开许可（本 crate 的规矩：`lib.rs` 的 `#![deny(unsafe_code)]` 不许整文件放开）。

/// `kernel32` 的 C 符号（`CreatePipe`；本 crate 是平台集中点）。
#[allow(unsafe_code)]
mod kernel32 {
    use core::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        /// 匿名管道：成功写两个**新**句柄并返回非 0。
        pub fn CreatePipe(read: *mut isize, write: *mut isize, attrs: *mut c_void, size: u32) -> i32;
        /// 本线程最近一次 Win32 错误码。
        pub fn GetLastError() -> u32;
        /// 打开文件／目录（拿 `BY_HANDLE_FILE_INFORMATION`；`dev`／`ino` 用）。
        pub fn CreateFileW(
            name: *const u16,
            desired_access: u32,
            share_mode: u32,
            attrs: *mut c_void,
            creation_disposition: u32,
            flags_and_attributes: u32,
            template: isize,
        ) -> isize;
        /// 句柄 ⇒ 卷序列号／文件索引（`BY_HANDLE_FILE_INFORMATION`）。
        pub fn GetFileInformationByHandle(handle: isize, info: *mut ByHandleFileInformation) -> i32;
        /// 关句柄。
        pub fn CloseHandle(handle: isize) -> i32;
    }

    /// `BY_HANDLE_FILE_INFORMATION`（`fileapi.h`；52 字节）。
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct ByHandleFileInformation {
        pub attributes: u32,
        pub creation_low: u32,
        pub creation_high: u32,
        pub access_low: u32,
        pub access_high: u32,
        pub write_low: u32,
        pub write_high: u32,
        pub volume_serial: u32,
        pub file_size_high: u32,
        pub file_size_low: u32,
        pub number_of_links: u32,
        pub file_index_high: u32,
        pub file_index_low: u32,
    }
}

use core::ffi::c_void;
use pyawa_capabilities::fs::{
    open_flag, whence, CapStatus, CpFsVtable, FileInfo, FileTimes, Handle,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

mod windows_fs;
pub(crate) use windows_fs::*;
pub use windows_fs::{WindowsFs};
mod windows_vtable;
pub(crate) use windows_vtable::*;

