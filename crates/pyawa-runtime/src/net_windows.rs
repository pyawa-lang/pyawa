// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Windows `net` 域的真实机器实现（`PLAN §12.20` W4）。
//!
//! 形状来自 [`pyawa_capabilities::net`]（`CP-12`：接口 crate 只含形状）；本文件是**真实实现**，
//! **逐槽位语义照** `net_posix.rs`：参数摆放（`state` 在前、出参在尾、`errno_out` 机器错误通道）、
//! `accept`／`getsockname`／`getpeername` 的**两段式**地址出参（`out_len` 回总长、只写
//! `min(总长, 容量)`）、`poll` 的两段式就绪集合（`out_len` 回就绪项**总数**）、
//! `timeout_ns < 0` 无限／`0` 轮询／`> 0` 按 ns → ms **向上取整**。
//!
//! # 平台面（本 crate 是平台依赖的**集中点**，`CX-4` 排除本 crate）
//!
//! 直接声明 **ws2_32** 的 C 符号（`extern "system"`）：`WSAStartup`／`socket`／`bind`／
//! `listen`／`accept`／`connect`／`send`／`recv`／`shutdown`／`getsockname`／`getpeername`／
//! `setsockopt`／`getsockopt`／`closesocket`／`WSAPoll`。`SOCKET` ＝ `usize`
//! （`INVALID_SOCKET` ＝ `usize::MAX`）；`WSAStartup(0x0202, …)` 用 [`OnceLock`] **进程内只做一次**
//! （Winsock 的启动是进程级引用计数；失败时每次调用都按机器错误回报，**不 panic、不假装成功**，
//! `CP-5`）。不在 provider 析构时 `WSACleanup`：组合根把 provider 泄漏到进程末（`lib.rs`），
//! 提前 cleanup 会让其它实例的 socket 失效 —— 如实不做。
//!
//! # errno 映射（`CM-20`：数字随平台、映射**按名字**）
//!
//! `WSAGetLastError()` 返回 **Winsock 错误码**（10004…），不是 POSIX `errno`；本文件按名字把它
//! 翻成 `pyawa_abi::platform_errno::HOST_ERRNO` 里的数值（表的唯一真相在 `pyawa-abi`）：
//! `10013→EACCES`、`10048→EADDRINUSE`、`10061→ECONNREFUSED`、`10054→ECONNRESET`、
//! `10060→ETIMEDOUT`、`10057→ENOTCONN`、`10038→ENOTSOCK`、`10053→ECONNABORTED`、
//! `10035→EWOULDBLOCK`、`10040→EMSGSIZE`、`10022→EINVAL`、`10014→EFAULT`、`10024→EMFILE`、
//! `10055→ENOBUFS`，其余（含 `WSAEINTR=10004` 之外的未知码）→ `EIO`。
//!
//! # 地址线（`CP-39`／`CP-47`）
//!
//! guest／线格式的族号是 **canonical**（POSIX）取值：`AF_INET`＝2、`AF_INET6`＝**10**。Winsock 的
//! `AF_INET` 同值，但 `AF_INET6` 是 **23** ⇒ 所有进内核的 `sa_family` 必须经
//! [`winsock_family_of_guest`] 映射；出参 `out_family` 一律回 **canonical**（2／10），不泄漏 23。
//!
//! - IPv4（`CP-39`）：`decode_ipv4` ⇒ `SOCKADDR_IN`（16B；`sin_family=2`、`sin_port` 网络序、
//!   `sin_addr` 4 字节）；反方向 `encode_ipv4` 回写 6B 线格式。
//! - IPv6（`CP-47`）：`decode_ipv6` ⇒ `SOCKADDR_IN6`（**28B**；`sin6_family=23`、`sin6_port`
//!   网络序、`sin6_addr` 16 字节、`sin6_flowinfo`／`sin6_scope_id` 置 0 —— v1 不带它们）；
//!   反方向 `encode_ipv6` 回写 18B 线格式。
//! - 其它族（`AF_UNIX` 等）**不支持** ⇒ 机器错误 `EAFNOSUPPORT`（`CP-6`，不假装成功）。
//!
//! 地址**出参**统一用 128B `SOCKADDR_STORAGE` 收：内核按族回填 16／28B 与 `length`；只用 16B
//! 缓冲接 IPv6 会让 `getsockname`／`accept` 报 `WSAEFAULT` 或截断。族由内核回填的 `sa_family`
//! 判定（2／23）⇒ 再解出 v4／v6 线格式。
//!
//! # `poll`（`SPEC-capabilities.md` §9.2）
//!
//! 真 `WSAPoll` ＋ **Linux poll 位集 ↔ Winsock 位集**翻译。两套位集同名常量**数值不同**
//! （Linux：`POLLIN=0x001`／`POLLOUT=0x004`／`POLLERR=0x008`／`POLLHUP=0x010`；
//! Winsock：`POLLRDNORM=0x100`／`POLLWRNORM=0x010`／`POLLERR=0x001`／`POLLHUP=0x002`）：
//! 进参把 Linux 位翻成 Winsock 位，出参 `revents` 再翻回 Linux 位。
//! `POLLPRI` **忽略**：Microsoft Winsock provider 不支持它（进参置了会让 `WSAPoll` 报
//! `WSAEINVAL`），出参也从不返回（`winsock2.h` 的 `POLLPRI=0x0400` 在本实现里不出现）。
//! `WSAPoll` 要求数组里**至少一个有效 socket**（空数组/全无效 ⇒ `WSAEINVAL`）⇒ `count == 0` 时
//! 本实现自己做**等价睡眠**（`< 0` 无限、`0` 立即、`> 0` 向上取整毫秒）。
//!
//! # `setsockopt`／`getsockopt`（`CP-3` 允许未实现；这里按 v1 需要的选项**如实接线**）
//!
//! guest 侧（`pyawa-stdlib` 的 `_socket_module`）传的是 **POSIX 选项号**；Winsock 的选项号
//! 是另一套（`SOL_SOCKET=0xFFFF` 等）⇒ 必须翻译，**不能原样转发**（转错会静默设错选项）。
//! 本片接：`SOL_SOCKET` 的 `SO_REUSEADDR`／`SO_TYPE`／`SO_ERROR`／`SO_SNDBUF`／`SO_RCVBUF`／
//! `SO_SNDTIMEO`／`SO_RCVTIMEO`、`IPPROTO_TCP` 的 `TCP_NODELAY`，以及 `IPPROTO_IPV6` 的
//! `IPV6_V6ONLY`（guest 26 ⇒ Winsock **27**；`CP-47` 的 asyncio `start_server("::1")` 依赖它）；
//! 其余按机器错误 `ENOPROTOOPT` 如实拒绝（`CP-6`：不假装成功）。超时选项按 Win32
//! **`DWORD` 毫秒**位传值（guest 的 int 毫秒 ⇒ `u32`；负值夹 `0`＝无超时）。
//!
//! # 如实边界
//!
//! 1. **`socketpair` 槽给 `None`**（`CP-3`）：Windows 没有 `socketpair(2)`；用 loopback 模拟
//!    （一对已连接 TCP）留后续轮次。`CP-5` 禁止把它编码成某个 `errno`。
//! 2. **`close` 对已关／未知句柄报 `Machine` ＋ `EBADF`**（`CP-18`）。注意这与 `net_posix`
//!    的"幂等 `Ok`"**不同**：实例能力表的幂等释放由 VM 侧 `Instance::net_close` 的
//!    `capability_release` 保证（重复释放不会走到 provider）。
//! 3. **单线程兼容边界**（`PLAN-milestones.md` §6）：`Mutex` 只护句柄表，**阻塞调用不持锁**；
//!    "一边 `close` 一边 `recv`"的句柄复用竞态不在本片承诺内（同 `net_posix`）。
//! 4. **`poll` 的零 socket 无限等待不可被唤醒**：Windows 没有 POSIX 信号那种可中断睡眠面 ⇒
//!    分片睡眠（本路径拿不到取消令牌，`CP-26` 的令牌化留 VM 侧适配）。
//!
//! `unsafe` 按**项**开许可（本 crate 的规矩：`lib.rs` 的 `#![deny(unsafe_code)]` 不许整文件放开）；
//! 每处 FFI 调用带 `SAFETY:`。

/// ws2_32 的 C 符号（`extern "system"`：Win32 ABI；`SOCKET` ＝ `usize`）。
#[allow(unsafe_code)]
mod sys {
    use core::ffi::c_void;

    #[link(name = "ws2_32")]
    unsafe extern "system" {
        /// `WSAStartup`（`lpWSAData` 指向 ≥ `sizeof(WSADATA)` 的可写缓冲）。
        pub fn WSAStartup(w_version_requested: u16, wsa_data: *mut c_void) -> i32;
        /// `socket(af, type, protocol)`；失败返回 `INVALID_SOCKET`。
        pub fn socket(af: i32, ty: i32, protocol: i32) -> usize;
        /// `bind(s, name, namelen)`。
        pub fn bind(s: usize, name: *const u8, namelen: i32) -> i32;
        /// `listen(s, backlog)`。
        pub fn listen(s: usize, backlog: i32) -> i32;
        /// `accept(s, addr, addrlen)`；新 socket 或 `INVALID_SOCKET`。
        pub fn accept(s: usize, addr: *mut u8, addrlen: *mut i32) -> usize;
        /// `connect(s, name, namelen)`。
        pub fn connect(s: usize, name: *const u8, namelen: i32) -> i32;
        /// `send(s, buf, len, flags)`；返回字节数或 `SOCKET_ERROR`。
        pub fn send(s: usize, buf: *const u8, len: i32, flags: i32) -> i32;
        /// `recv(s, buf, len, flags)`；返回字节数或 `SOCKET_ERROR`。
        pub fn recv(s: usize, buf: *mut u8, len: i32, flags: i32) -> i32;
        /// `shutdown(s, how)`（`SD_RECEIVE=0`／`SD_SEND=1`／`SD_BOTH=2`）。
        pub fn shutdown(s: usize, how: i32) -> i32;
        /// `getsockname(s, name, namelen)`。
        pub fn getsockname(s: usize, name: *mut u8, namelen: *mut i32) -> i32;
        /// `getpeername(s, name, namelen)`。
        pub fn getpeername(s: usize, name: *mut u8, namelen: *mut i32) -> i32;
        /// `setsockopt(s, level, optname, optval, optlen)`（`optlen` 是 `int`）。
        pub fn setsockopt(s: usize, level: i32, optname: i32, optval: *const u8, optlen: i32)
        -> i32;
        /// `getsockopt(s, level, optname, optval, optlen)`（`optlen` 是 `int*`）。
        pub fn getsockopt(s: usize, level: i32, optname: i32, optval: *mut u8, optlen: *mut i32)
        -> i32;
        /// `closesocket(s)`。
        pub fn closesocket(s: usize) -> i32;
        /// `WSAPoll(fdArray, fds, timeout)`：注意第二参是 `ULONG`（不是 BSD 的 `nfds_t`）。
        pub fn WSAPoll(fd_array: *mut super::WsaPollFd, fds: u32, timeout: i32) -> i32;
        /// `WSAGetLastError()`：本线程最近一次 Winsock 错误码。
        pub fn WSAGetLastError() -> i32;
    }
}

use core::ffi::c_void;
use pyawa_capabilities::net::{
    decode_ipv4, decode_ipv6, encode_ipv4, encode_ipv6, family, socket_type, CapStatus, CpNetVtable,
    PollFd, SocketHandle, SOCKADDR_V1_IPV4_LEN, SOCKADDR_V1_IPV6_LEN,
};
use pyawa_core::Instance;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

mod winsock;
pub(crate) use winsock::*;
pub use winsock::{raw_socket_for_handle, WindowsNet};
mod winsock_vtable;
pub(crate) use winsock_vtable::*;

