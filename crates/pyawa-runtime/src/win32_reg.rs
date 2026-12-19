// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **Windows 注册表的真实 Win32 语义**（`PLAN §12.24` 的"真实语义首批"）。
//!
//! # 分层（`CX-4` 的硬约束）
//!
//! 平台 FFI **只在本 crate**（`pyawa-runtime` 是平台依赖的集中点）。`pyawa-stdlib` 的 `winreg`
//! 模块保留"诚实桩"（名字齐、调用如实 `NotImplementedError`），由本模块在**便利装配路径**
//! （`paL_newstate`／CLI）上把同名函数**替换**成真实实现：
//!
//! * `paL_newstate`（电池版）与 CLI：真实注册表；
//! * 裸 ABI 宿主（自己 `pa_create` ＋ `pyawa_stdlib::install`）：仍是诚实桩——平台钩子要宿主
//!   显式选择（如实登记，见 `PLAN §12.24`）。
//!
//! # 真实语义首批（照 CPython 3.14 `winreg` 的常用面）
//!
//! `OpenKey`／`OpenKeyEx`／`CreateKey`／`CreateKeyEx`／`CloseKey`／`FlushKey`／
//! `SetValue`／`SetValueEx`／`QueryValue`／`QueryValueEx`／`EnumKey`／`EnumValue`／
//! `DeleteValue`／`DeleteKey`。
//!
//! 值类型：`REG_SZ`／`REG_EXPAND_SZ`（str）、`REG_DWORD`／`REG_QWORD`（int）、
//! `REG_BINARY`（bytes）、`REG_MULTI_SZ`（list[str]）。
//!
//! # 如实边界
//!
//! * 异常类型只映射常用的三种（`FileNotFoundError`／`PermissionError`／`OSError`）；
//!   **`OSError.winerror` 属性没有接**（消息里带 `[WinError n]`，属性面见 `§12.24` 剩余）；
//! * 安全描述符（`PySECURITY_ATTRIBUTES`）／`REG_LINK`／`REG_NONE` 等长尾类型未接；
//! * 句柄是 VM 侧旁表里的 `int`（与 `fd`／socket 句柄同一"provider 自管号段"手法，`CP-31`）。

#[allow(unsafe_code)]
mod sys {
    use super::{c_void, Hkey};

    #[link(name = "advapi32")]
    unsafe extern "system" {
        pub fn RegOpenKeyExW(
            hkey: Hkey,
            sub_key: *const u16,
            options: u32,
            sam: u32,
            out: *mut Hkey,
        ) -> i32;
        pub fn RegCreateKeyExW(
            hkey: Hkey,
            sub_key: *const u16,
            reserved: u32,
            class: *const u16,
            options: u32,
            sam: u32,
            security: *mut c_void,
            out: *mut Hkey,
            disposition: *mut u32,
        ) -> i32;
        pub fn RegCloseKey(hkey: Hkey) -> i32;
        pub fn RegFlushKey(hkey: Hkey) -> i32;
        pub fn RegSetValueExW(
            hkey: Hkey,
            name: *const u16,
            reserved: u32,
            ty: u32,
            data: *const u8,
            count: u32,
        ) -> i32;
        pub fn RegQueryValueExW(
            hkey: Hkey,
            name: *const u16,
            reserved: *mut u32,
            ty: *mut u32,
            data: *mut u8,
            count: *mut u32,
        ) -> i32;
        pub fn RegEnumKeyExW(
            hkey: Hkey,
            index: u32,
            name: *mut u16,
            name_len: *mut u32,
            reserved: *mut u32,
            class: *mut u16,
            class_len: *mut u32,
            last_write: *mut u64,
        ) -> i32;
        pub fn RegEnumValueW(
            hkey: Hkey,
            index: u32,
            name: *mut u16,
            name_len: *mut u32,
            reserved: *mut u32,
            ty: *mut u32,
            data: *mut u8,
            data_len: *mut u32,
        ) -> i32;
        pub fn RegDeleteValueW(hkey: Hkey, name: *const u16) -> i32;
        pub fn RegDeleteKeyExW(hkey: Hkey, sub_key: *const u16, sam: u32, reserved: u32) -> i32;
    }
}

// --------------------------------------------------------------------------- //
// 实参读取（与 stdlib 的 clinic 口径同形：整数/字符串；kwargs 不支持）
// --------------------------------------------------------------------------- //

use core::ffi::c_void;

mod registry;
pub use registry::*;
