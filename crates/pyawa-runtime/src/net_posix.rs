// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `net` 域的真实机器实现（`DESIGN.md` §7：本 crate 是平台依赖的**集中点**）。
//!
//! 形状来自 [`pyawa_capabilities::net`]（`CP-12`：接口 crate 只含形状）；本文件是**真实实现**。
//!
//! # 本片的如实范围（`P3-29` 首片）
//!
//! **已实现**：`socketpair`（`CP-38`）／`socket`／`send`／`recv`／`close`（`CP-17`）／
//! **`poll`**（`SPEC-capabilities.md` §9.2 的"就绪集合"，`T-CP-3` 的 provider 底座）。
//! **未实现**：`connect`／`bind`／`listen`／`accept`／`shutdown`／`getsockname`／`getpeername`／
//! `getsockopt`／`setsockopt` —— vtable 里**留 `None`**（`CP-3`：只有该操作未实现，绝不假装成功）。
//!
//! # `poll` 口径（本轮）
//!
//! - 真 `poll(2)`；`events`／`revents` 就是 **poll(2) 的位集**（`PollFd` 的形状归
//!   `pyawa_capabilities::net` ✓）。**只接受 `net` 域的句柄**：VM 侧（core 的 `select` 入口）
//!   在调用前分流其它域的 fd（常规文件恒就绪），本槽对**未知句柄**报机器错误 `EBADF`。
//! - `timeout_ns`：`< 0` ＝ 无限等待；`0` ＝ 立即返回（轮询）；`> 0` ＝ 至多等这么久
//!   （**ns → ms 向上取整**，保证不会比请求更早返回；超 `i32::MAX` ms 按上限夹）。
//! - `EINTR` 重试：按**截止时刻**重算剩余 timeout（永不无限续命）。
//! - 出参**两段式**（同 `fs` 的 `listdir`）：`out_len` 回**就绪项总数**，只写
//!   `min(总数, 容量)` 项（输入序）；调用方见总数超容量就扩容重试。
//!
//! # `fd` 语义（`CP-31`，如实记差距）
//!
//! `CP-31` 要求 `fd` ＝ **实例能力表下标**（分配／释放／复制在 VM 侧）。本片沿用 `fs` 域的先例：
//! provider 自管一个**不透明句柄号段**（**从 3 起**，同 [`crate::fs_posix::PosixFs`]），
//! VM 侧适配层把它当 `fd` 原样交给 Python —— 因此：
//! - 单域内 `fd` 是 int、可关、关后报 `EBADF`（`CP-17`／`CP-18` ✓）；
//! - **跨域统一编号尚未落地**：`fs` 与 `net` 的号段各自从 3 起 ⇒ 同一个 `fd` 数字可能指两个
//!   不同能力（`select`／`os.dup2` 那一族的 `T-CP-3` 前件）⇒ 这是**已知缺口**，等实例能力表
//!   专项（VM 侧 `fd` 表）落地时收口。
//!
//! # 平台口径
//!
//! 直接用 `socketpair(2)`／`socket(2)`／`send(2)`／`recv(2)`／`close(2)` 的 C 符号（本 crate 是
//! 平台集中点，`CX-4` 排除本 crate）；`unsafe` 按**项**开许可（本 crate 的规矩：不许整文件放开）。
//! `send` 带 `MSG_NOSIGNAL`（Linux 取值）以免"对端已关"把进程用 `SIGPIPE` 杀掉 —— 参照实现在
//! 进程级忽略 `SIGPIPE`，本层不能做进程级设置（多实例隔离），故按调用点抑制。
//!
//! # 并发口径
//!
//! 本层只保证 `Mutex` 下句柄表一致；**阻塞调用不持锁**（否则一个 `recv` 会卡住同 provider 的
//! 其它 socket）。M5 的兼容边界是**单线程**（`PLAN-milestones.md` §6），多线程下"一边 `close`
//! 一边 `recv`"的 fd 复用竞态**不在本片承诺内**（如实记）。

/// C 符号（`socket`／`socketpair`／`send`／`recv`／`close` 的 POSIX 名）。
#[allow(unsafe_code)]
mod sys {
    use core::ffi::{c_int, c_void};

    unsafe extern "C" {
        /// `socket(2)`。
        pub fn socket(domain: c_int, ty: c_int, protocol: c_int) -> c_int;
        /// `socketpair(2)`。
        pub fn socketpair(domain: c_int, ty: c_int, protocol: c_int, sv: *mut c_int) -> c_int;
        /// `send(2)`。
        pub fn send(fd: c_int, buf: *const c_void, len: usize, flags: c_int) -> isize;
        /// `recv(2)`。
        pub fn recv(fd: c_int, buf: *mut c_void, len: usize, flags: c_int) -> isize;
        /// `bind(2)`。
        pub fn bind(fd: c_int, addr: *const c_void, len: u32) -> c_int;
        /// `connect(2)`。
        pub fn connect(fd: c_int, addr: *const c_void, len: u32) -> c_int;
        /// `listen(2)`。
        pub fn listen(fd: c_int, backlog: c_int) -> c_int;
        /// `accept(2)`（阻塞；成功返回新 fd，地址经 `addr`／`len` 两段式出参）。
        pub fn accept(fd: c_int, addr: *mut c_void, len: *mut u32) -> c_int;
        /// `getsockname(2)`。
        pub fn getsockname(fd: c_int, addr: *mut c_void, len: *mut u32) -> c_int;
        /// `getpeername(2)`。
        pub fn getpeername(fd: c_int, addr: *mut c_void, len: *mut u32) -> c_int;
        /// `shutdown(2)`。
        pub fn shutdown(fd: c_int, how: c_int) -> c_int;
        /// `setsockopt(2)`。
        pub fn setsockopt(
            fd: c_int,
            level: c_int,
            optname: c_int,
            optval: *const c_void,
            optlen: u32,
        ) -> c_int;
        /// `close(2)`。
        pub fn close(fd: c_int) -> c_int;
        /// `poll(2)`（`fds` 必须是 [`super::KernelPollFd`]；`nfds_t` 在 POSIX 里是 `unsigned long`）。
        pub fn poll(
            fds: *mut super::KernelPollFd,
            nfds: core::ffi::c_ulong,
            timeout: c_int,
        ) -> c_int;
    }
}

#[cfg(test)]
use pyawa_capabilities::net::CpNetVtable;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vtable_carries_the_shared_abi_version_and_its_own_size() {
        let provider = PosixNet::new();
        let table = provider.vtable();
        assert_eq!(table.version, pyawa_abi::PA_ABI_VERSION, "CP-30／AB-39");
        assert_eq!(table.size as usize, core::mem::size_of::<CpNetVtable>());
        assert!(!table.state.is_null());
        assert!(table.socketpair.is_some() && table.send.is_some() && table.recv.is_some());
        assert!(table.close.is_some());
        // **`P3-29` round 37**：AF_INET 的 TCP 面向已真接线（8 个槽不再是 None）——
        // 其余（IPv6／UNIX 地址线、真超时、sendto/recvfrom/getsockopt）如实未接（见模块文档）。
        assert!(table.connect.is_some() && table.bind.is_some());
        assert!(table.listen.is_some() && table.accept.is_some());
        assert!(table.getsockname.is_some() && table.getpeername.is_some());
        assert!(table.shutdown.is_some() && table.setsockopt.is_some());
        assert!(table.getsockopt.is_none(), "`getsockopt` 仍如实未接（CP-3）");
        assert!(table.poll.is_some(), "`poll` 槽（T-CP-3 的底座）本片已实现");
    }
}
mod unix_net;
pub use unix_net::*;
