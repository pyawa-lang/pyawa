// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`_winapi`／`_overlapped` 的最小真实语义**（`PLAN §12.24` 真实语义第二批）。
//!
//! # 分层（`CX-4`）
//!
//! 平台 FFI 只在本 crate（`pyawa-runtime`）；`pyawa-stdlib` 的 `_winapi`／`_overlapped`
//! 桩由**便利装配路径**（`paL_newstate`／CLI）替换/覆盖（与 `win32_reg` 同一手法）。
//!
//! # 真实现面（首批）
//!
//! - `_winapi`：`CreateEvent`／`SetEvent`／`ResetEvent`／`CloseHandle`／
//!   `WaitForSingleObject`／`CreateIoCompletionPort`／`PostQueuedCompletionStatus`／
//!   `GetQueuedCompletionStatus`／`GetLastError`／`GetCurrentProcessId`／`GetCurrentThreadId`
//!   —— 都是**真 Win32 调用**；句柄走本模块的旁表（`int` 编号，`CP-31` provider 自管号段手法）。
//! - `_overlapped.Overlapped`：**真**对象（一个 `OVERLAPPED` 内存 ＋ 真事件句柄），
//!   `Close()`／`event`／`address`／`GetOverlappedResult()` 是真语义。
//! - **P1 文件重叠 I/O（2026-11-22）**：`_winapi.CreateFile`＋`Overlapped.ReadFile`／
//!   `WriteFile`／`GetOverlappedResult`／`getresult` 已接真实 Win32；Windows 测试见
//!   `crates/pyawa-runtime/tests/windows_overlapped.rs`。
//! - **P5 IPv6 数据面（R2；`CP-47`）**：`ConnectEx`（IPv6 4 元组）／`BindLocal`／
//!   `inet_pton`／`inet_ntop` 支持 IPv6；guest 族号是 canonical 10、Winsock 是 23 ⇒
//!   进内核前**必须映射**。guest `_socket` 的 IPv6 地址线（`R3`）未接 ⇒ asyncio IPv6 仍不可用。
//!
//! # 如实边界（`DIV-` 口径）
//!
//! **P1 文件**已接；**pipe/socket** 的 `ReadFileInto`／`WSARecv`／`WSASend`／
//! `ConnectNamedPipe` 仍如实 `NotImplementedError`（不假装成功）。因此 Windows Proactor
//! 事件循环仍**不能**完整跑 subprocess/pipe；剩余见
//! `docs/rounds/spikes/2026-11-22-proactor-dataplane-plan.md`。

#[allow(unsafe_code)]
mod sys {
    use super::{c_void, HandleRaw, OverlappedInner, ProcessInformation, StartupInfoW};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn CreateEventW(
            attributes: *mut c_void,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> HandleRaw;
        pub fn SetEvent(handle: HandleRaw) -> i32;
        pub fn ResetEvent(handle: HandleRaw) -> i32;
        pub fn CloseHandle(handle: HandleRaw) -> i32;
        pub fn WaitForSingleObject(handle: HandleRaw, milliseconds: u32) -> u32;
        pub fn GetLastError() -> u32;
        pub fn CreateIoCompletionPort(
            file_handle: HandleRaw,
            existing: HandleRaw,
            key: usize,
            threads: u32,
        ) -> HandleRaw;
        pub fn PostQueuedCompletionStatus(
            iocp: HandleRaw,
            transferred: u32,
            key: usize,
            overlapped: *mut OverlappedInner,
        ) -> i32;
        pub fn GetQueuedCompletionStatus(
            iocp: HandleRaw,
            transferred: *mut u32,
            key: *mut usize,
            overlapped: *mut *mut OverlappedInner,
            timeout: u32,
        ) -> i32;
        pub fn GetCurrentProcessId() -> u32;
        pub fn GetCurrentThreadId() -> u32;
        pub fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *mut c_void,
            disposition: u32,
            flags: u32,
            template: HandleRaw,
        ) -> HandleRaw;
        pub fn ReadFile(
            file: HandleRaw,
            buffer: *mut c_void,
            bytes: u32,
            transferred: *mut u32,
            overlapped: *mut OverlappedInner,
        ) -> i32;
        pub fn WriteFile(
            file: HandleRaw,
            buffer: *const c_void,
            bytes: u32,
            transferred: *mut u32,
            overlapped: *mut OverlappedInner,
        ) -> i32;
        pub fn GetOverlappedResult(
            file: HandleRaw,
            overlapped: *mut OverlappedInner,
            transferred: *mut u32,
            wait: i32,
        ) -> i32;
        pub fn CreateNamedPipeW(
            name: *const u16,
            open_mode: u32,
            pipe_mode: u32,
            max_instances: u32,
            out_buffer_size: u32,
            in_buffer_size: u32,
            default_timeout: u32,
            security: *mut c_void,
        ) -> HandleRaw;
        pub fn ConnectNamedPipe(pipe: HandleRaw, overlapped: *mut OverlappedInner) -> i32;
        pub fn CancelIoEx(file: HandleRaw, overlapped: *mut OverlappedInner) -> i32;
        pub fn CreatePipe(
            read_pipe: *mut HandleRaw,
            write_pipe: *mut HandleRaw,
            security: *mut c_void,
            size: u32,
        ) -> i32;
        pub fn GetStdHandle(which: u32) -> HandleRaw;
        pub fn GetCurrentProcess() -> HandleRaw;
        pub fn DuplicateHandle(
            source_process: HandleRaw,
            source_handle: HandleRaw,
            target_process: HandleRaw,
            target_handle: *mut HandleRaw,
            desired_access: u32,
            inherit: i32,
            options: u32,
        ) -> i32;
        pub fn GetFileType(handle: HandleRaw) -> u32;
        pub fn GetExitCodeProcess(handle: HandleRaw, code: *mut u32) -> i32;
        pub fn TerminateProcess(handle: HandleRaw, code: u32) -> i32;
        pub fn InitializeProcThreadAttributeList(
            list: *mut c_void,
            count: u32,
            flags: u32,
            size: *mut usize,
        ) -> i32;
        pub fn UpdateProcThreadAttribute(
            list: *mut c_void,
            flags: u32,
            attribute: usize,
            value: *mut c_void,
            size: usize,
            previous: *mut c_void,
            return_size: *mut usize,
        ) -> i32;
        pub fn RegisterWaitForSingleObject(
            wait_handle: *mut HandleRaw,
            handle: HandleRaw,
            callback: Option<unsafe extern "system" fn(*mut c_void, u8)>,
            context: *mut c_void,
            timeout: u32,
            flags: u32,
        ) -> i32;
        pub fn UnregisterWaitEx(wait_handle: HandleRaw, completion_event: HandleRaw) -> i32;
        pub fn CreateProcessW(
            application_name: *const u16,
            command_line: *mut u16,
            process_attributes: *mut c_void,
            thread_attributes: *mut c_void,
            inherit_handles: i32,
            creation_flags: u32,
            environment: *mut c_void,
            current_directory: *const u16,
            startup_info: *const StartupInfoW,
            process_information: *mut ProcessInformation,
        ) -> i32;
    }
}

#[allow(unsafe_code)]
mod mswsock {
    use super::{c_void, HandleRaw, OverlappedInner};

    #[link(name = "mswsock")]
    unsafe extern "system" {
        pub fn AcceptEx(
            listen_socket: HandleRaw,
            accept_socket: HandleRaw,
            output_buffer: *mut c_void,
            receive_data_length: u32,
            local_address_length: u32,
            remote_address_length: u32,
            bytes_received: *mut u32,
            overlapped: *mut OverlappedInner,
        ) -> i32;
    }
}

#[allow(unsafe_code)]
mod winsock {
    use super::{c_void, HandleRaw, OverlappedInner, WsaBuf};

    #[link(name = "ws2_32")]
    unsafe extern "system" {
        pub fn WSARecv(
            socket: HandleRaw,
            buffers: *mut WsaBuf,
            count: u32,
            transferred: *mut u32,
            flags: *mut u32,
            overlapped: *mut OverlappedInner,
            completion: *mut c_void,
        ) -> i32;
        pub fn WSASend(
            socket: HandleRaw,
            buffers: *const WsaBuf,
            count: u32,
            transferred: *mut u32,
            flags: u32,
            overlapped: *mut OverlappedInner,
            completion: *mut c_void,
        ) -> i32;
        pub fn WSAGetLastError() -> i32;
        pub fn socket(address_family: i32, socket_type: i32, protocol: i32) -> usize;
        pub fn closesocket(socket: usize) -> i32;
        pub fn WSAIoctl(
            socket: HandleRaw,
            code: u32,
            in_buffer: *mut c_void,
            in_size: u32,
            out_buffer: *mut c_void,
            out_size: u32,
            bytes_returned: *mut u32,
            overlapped: *mut OverlappedInner,
            completion: *mut c_void,
        ) -> i32;
        pub fn bind(socket: usize, name: *const u8, name_len: i32) -> i32;
        pub fn inet_pton(family: i32, src: *const u8, dst: *mut u8) -> i32;
        pub fn inet_ntop(family: i32, src: *const u8, dst: *mut u8, size: usize) -> *const u8;
    }
}

use core::ffi::c_void;
use core::ptr::NonNull;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use pyawa_capabilities::net::family;
use pyawa_core::{BuiltinFunctionObject, ExecError, Header, Instance};

mod types;
pub(crate) use types::*;
mod process;
pub(crate) use process::*;
mod overlapped;
pub(crate) use overlapped::*;
mod install;
pub use install::{install, install_cli_msvcrt_compat, install_proactor_signal_compat};

