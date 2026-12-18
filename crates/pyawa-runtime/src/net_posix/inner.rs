// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use core::ffi::c_void;
use pyawa_capabilities::net::{CapStatus, CpNetVtable, SocketHandle};
use std::collections::HashMap;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// `send(2)` 的 `MSG_NOSIGNAL`（Linux 取值；本 crate 是平台集中点）。
pub(crate) const MSG_NOSIGNAL: i32 = 0x4000;

/// 内核 `struct pollfd`（`poll(2)` 的线形状；取值是**平台 ABI**，本 crate 是平台集中点 ✓）。
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct KernelPollFd {
    fd: RawFd,
    events: i16,
    revents: i16,
}

/// `net` 域的 provider 状态：句柄表（`CP-17`：`close` 即释放）。
#[derive(Default)]
pub struct PosixNet {
    sockets: Mutex<HashMap<u64, OwnedFd>>,
    next: AtomicU64,
}

impl PosixNet {
    /// 新建一个 provider（句柄从 **3** 起；`0`／`1`／`2` 留给 `fs` 域的标准流约定）。
    pub fn new() -> Self {
        Self { sockets: Mutex::new(HashMap::new()), next: AtomicU64::new(3) }
    }

    /// 本 provider 的 vtable（`CP-30`／`AB-39`：`version` ＝ `PA_ABI_VERSION`）。
    ///
    /// **调用方必须保证** `self` 活得比该 vtable 久（CLI 里就是一个栈上局部）。
    pub fn vtable(&self) -> CpNetVtable {
        CpNetVtable {
            version: pyawa_abi::PA_ABI_VERSION,
            size: core::mem::size_of::<CpNetVtable>() as u32,
            state: (self as *const Self).cast_mut().cast::<c_void>(),
            socket: Some(net_socket),
            connect: Some(net_connect),
            bind: Some(net_bind),
            listen: Some(net_listen),
            accept: Some(net_accept),
            send: Some(net_send),
            recv: Some(net_recv),
            shutdown: Some(net_shutdown),
            getsockname: Some(net_getsockname),
            getpeername: Some(net_getpeername),
            getsockopt: None,
            setsockopt: Some(net_setsockopt),
            poll: Some(net_poll),
            socketpair: Some(net_socketpair),
            close: Some(net_close),
        }
    }

    /// 句柄 ⇒ 原始 `fd`；**已关／未知 ⇒ `None`**（`CP-18` 的 `EBADF` 形状由调用方给）。
    pub(crate) fn fd_of(&self, handle: SocketHandle) -> Option<RawFd> {
        self.sockets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&handle.0)
            .map(OwnedFd::as_raw_fd)
    }

    /// 收下一枚新 `fd`，返回不透明句柄（`CP-31` 的句柄号段见模块文档）。
    pub(crate) fn insert(&self, fd: OwnedFd) -> SocketHandle {
        let handle = self.next.fetch_add(1, Ordering::Relaxed);
        self.sockets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(handle, fd);
        SocketHandle(handle)
    }
}

/// 一次失败调用之后取宿主 `errno`（`std::io::Error::last_os_error` 直接读本线程 `errno`）。
pub(crate) fn last_errno() -> i32 {
    errno_of(&std::io::Error::last_os_error())
}

/// 把 `io::Error` 折成 `errno`：优先用宿主的原生值；没有原生值的借用 `EIO`（同 `fs_posix`）。
pub(crate) fn errno_of(error: &std::io::Error) -> i32 {
    match error.raw_os_error() {
        Some(value) => value,
        None => fallback_errno("EIO"),
    }
}

pub(crate) fn fallback_errno(name: &str) -> i32 {
    // 宿主 errno 表的**唯一真相**在 `pyawa_abi`（`CM-19`／`CM-20`）。
    pyawa_abi::platform_errno::HOST_ERRNO
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, value)| *value as i32)
        .unwrap_or(0)
}

pub(crate) fn ebadf() -> i32 {
    fallback_errno("EBADF")
}

pub(crate) fn eintr() -> i32 {
    fallback_errno("EINTR")
}

/// 内核 `sockaddr_in`（Linux 布局；本 crate 是平台集中点）。
///
/// `port`／`addr` 用**字节数组**而不是整数，避免主机字节序把网络序写反。
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct KernelSockaddrIn {
    family: u16,
    port: [u8; 2],
    addr: [u8; 4],
    zero: [u8; 8],
}

/// `CP-39` 的 v1 线格式 ⇒ 内核 `sockaddr_in`；**只有 `AF_INET` 在 v1 里**，
/// 其它族按真实机器语义回 `EAFNOSUPPORT`（调用方据此走 `OSError`，`CP-6`）。
pub(crate) fn sockaddr_in_of(family: i32, wire: &[u8]) -> Result<KernelSockaddrIn, i32> {
    if family != pyawa_capabilities::net::family::AF_INET {
        return Err(fallback_errno("EAFNOSUPPORT"));
    }
    let Some((addr, port)) = pyawa_capabilities::net::decode_ipv4(wire) else {
        return Err(fallback_errno("EINVAL"));
    };
    Ok(KernelSockaddrIn {
        family: family as u16,
        port: port.to_be_bytes(),
        addr,
        zero: [0; 8],
    })
}

/// 内核 `sockaddr` 出参 ⇒ `CP-39` 线格式（两段式：`out_len` 回总长，`out` 只写 `min(总长, 容量)`）。
#[allow(unsafe_code)]
pub(crate) fn write_sockaddr_out(
    family: i32,
    port: [u8; 2],
    addr: [u8; 4],
    out: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> CapStatus {
    let wire = pyawa_capabilities::net::encode_ipv4(addr, u16::from_be_bytes(port));
    let written = wire.len().min(capacity);
    if !out.is_null() && written > 0 {
        // SAFETY: `out` 由调用方按 `capacity` 给出；源与目标不重叠。
        unsafe { core::ptr::copy_nonoverlapping(wire.as_ptr(), out, written) };
    }
    // SAFETY: 出参由调用方提供。
    unsafe { *out_len = wire.len() };
    let _ = family;
    CapStatus::Ok
}

/// `bind(sock, family, addr)`：`AF_INET` 的 `CP-39` 线格式 ⇒ 真 `bind(2)`。
#[allow(unsafe_code)]
extern "C" fn net_bind(
    state: *mut c_void,
    socket: SocketHandle,
    family: i32,
    addr: *const u8,
    addr_len: usize,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同 `net_send`。
    let provider = unsafe { &*(state as *const PosixNet) };
    let Some(fd) = provider.fd_of(socket) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = ebadf() };
        return CapStatus::Machine;
    };
    // SAFETY: 调用方按 vtable 契约给出 `addr`／`addr_len`。
    let wire = unsafe { core::slice::from_raw_parts(addr, addr_len) };
    let sockaddr = match sockaddr_in_of(family, wire) {
        Ok(value) => value,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    // SAFETY: `sockaddr` 是有效的 `sockaddr_in`，长度取它的字节数。
    let result = unsafe {
        sys::bind(
            fd,
            (&sockaddr as *const KernelSockaddrIn).cast::<c_void>(),
            core::mem::size_of::<KernelSockaddrIn>() as u32,
        )
    };
    if result == 0 {
        CapStatus::Ok
    } else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = last_errno() };
        CapStatus::Machine
    }
}

/// `connect(sock, family, addr)`：`AF_INET` 的 `CP-39` 线格式 ⇒ 真 `connect(2)`。
#[allow(unsafe_code)]
extern "C" fn net_connect(
    state: *mut c_void,
    socket: SocketHandle,
    family: i32,
    addr: *const u8,
    addr_len: usize,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同 `net_send`。
    let provider = unsafe { &*(state as *const PosixNet) };
    let Some(fd) = provider.fd_of(socket) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = ebadf() };
        return CapStatus::Machine;
    };
    // SAFETY: 调用方按 vtable 契约给出 `addr`／`addr_len`。
    let wire = unsafe { core::slice::from_raw_parts(addr, addr_len) };
    let sockaddr = match sockaddr_in_of(family, wire) {
        Ok(value) => value,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    loop {
        // SAFETY: 同 `net_bind`；`EINTR` 重试（与 send／recv 同口径）。
        let result = unsafe {
            sys::connect(
                fd,
                (&sockaddr as *const KernelSockaddrIn).cast::<c_void>(),
                core::mem::size_of::<KernelSockaddrIn>() as u32,
            )
        };
        if result == 0 {
            return CapStatus::Ok;
        }
        let errno = last_errno();
        if errno == eintr() {
            continue;
        }
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = errno };
        return CapStatus::Machine;
    }
}

/// `listen(sock, backlog)`。
#[allow(unsafe_code)]
extern "C" fn net_listen(
    state: *mut c_void,
    socket: SocketHandle,
    backlog: i32,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同 `net_send`。
    let provider = unsafe { &*(state as *const PosixNet) };
    let Some(fd) = provider.fd_of(socket) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = ebadf() };
        return CapStatus::Machine;
    };
    // SAFETY: fd 来自句柄表；backlog 原样转发。
    let result = unsafe { sys::listen(fd, backlog) };
    if result == 0 {
        CapStatus::Ok
    } else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = last_errno() };
        CapStatus::Machine
    }
}

/// `accept(sock)` ⇒ 新 socket 能力 ＋ 地址（两段式出参）。
#[allow(unsafe_code)]
extern "C" fn net_accept(
    state: *mut c_void,
    socket: SocketHandle,
    out_socket: *mut SocketHandle,
    out_family: *mut i32,
    out_addr: *mut u8,
    out_capacity: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同 `net_send`。
    let provider = unsafe { &*(state as *const PosixNet) };
    let Some(fd) = provider.fd_of(socket) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = ebadf() };
        return CapStatus::Machine;
    };
    let mut sockaddr = KernelSockaddrIn {
        family: 0,
        port: [0; 2],
        addr: [0; 4],
        zero: [0; 8],
    };
    let mut length = core::mem::size_of::<KernelSockaddrIn>() as u32;
    loop {
        // SAFETY: `sockaddr`／`length` 是本函数持有的可写出参。
        let raw = unsafe {
            sys::accept(
                fd,
                (&mut sockaddr as *mut KernelSockaddrIn).cast::<c_void>(),
                &mut length,
            )
        };
        if raw < 0 {
            let errno = last_errno();
            if errno == eintr() {
                continue;
            }
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
        // SAFETY: `raw` 是刚由 accept(2) 交回、尚未交给别人的 fd。
        let owned = unsafe { OwnedFd::from_raw_fd(raw) };
        let handle = provider.insert(owned);
        // SAFETY: 出参由调用方提供。
        unsafe {
            *out_socket = handle;
            *out_family = pyawa_capabilities::net::family::AF_INET;
        }
        return write_sockaddr_out(
            pyawa_capabilities::net::family::AF_INET,
            sockaddr.port,
            sockaddr.addr,
            out_addr,
            out_capacity,
            out_len,
        );
    }
}

/// `getsockname(sock)` ⇒ 本地地址（两段式出参）。
#[allow(unsafe_code)]
extern "C" fn net_getsockname(
    state: *mut c_void,
    socket: SocketHandle,
    out_family: *mut i32,
    out_addr: *mut u8,
    out_capacity: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同 `net_send`。
    let provider = unsafe { &*(state as *const PosixNet) };
    let Some(fd) = provider.fd_of(socket) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = ebadf() };
        return CapStatus::Machine;
    };
    let mut sockaddr = KernelSockaddrIn {
        family: 0,
        port: [0; 2],
        addr: [0; 4],
        zero: [0; 8],
    };
    let mut length = core::mem::size_of::<KernelSockaddrIn>() as u32;
    // SAFETY: `sockaddr`／`length` 是本函数持有的可写出参。
    let result = unsafe {
        sys::getsockname(
            fd,
            (&mut sockaddr as *mut KernelSockaddrIn).cast::<c_void>(),
            &mut length,
        )
    };
    if result != 0 {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = last_errno() };
        return CapStatus::Machine;
    }
    // SAFETY: 出参由调用方提供。
    unsafe { *out_family = pyawa_capabilities::net::family::AF_INET };
    write_sockaddr_out(
        pyawa_capabilities::net::family::AF_INET,
        sockaddr.port,
        sockaddr.addr,
        out_addr,
        out_capacity,
        out_len,
    )
}

/// `getpeername(sock)` ⇒ 对端地址（两段式出参）。
#[allow(unsafe_code)]
extern "C" fn net_getpeername(
    state: *mut c_void,
    socket: SocketHandle,
    out_family: *mut i32,
    out_addr: *mut u8,
    out_capacity: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同 `net_send`。
    let provider = unsafe { &*(state as *const PosixNet) };
    let Some(fd) = provider.fd_of(socket) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = ebadf() };
        return CapStatus::Machine;
    };
    let mut sockaddr = KernelSockaddrIn {
        family: 0,
        port: [0; 2],
        addr: [0; 4],
        zero: [0; 8],
    };
    let mut length = core::mem::size_of::<KernelSockaddrIn>() as u32;
    // SAFETY: `sockaddr`／`length` 是本函数持有的可写出参。
    let result = unsafe {
        sys::getpeername(
            fd,
            (&mut sockaddr as *mut KernelSockaddrIn).cast::<c_void>(),
            &mut length,
        )
    };
    if result != 0 {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = last_errno() };
        return CapStatus::Machine;
    }
    // SAFETY: 出参由调用方提供。
    unsafe { *out_family = pyawa_capabilities::net::family::AF_INET };
    write_sockaddr_out(
        pyawa_capabilities::net::family::AF_INET,
        sockaddr.port,
        sockaddr.addr,
        out_addr,
        out_capacity,
        out_len,
    )
}

/// `shutdown(sock, how)`。
#[allow(unsafe_code)]
extern "C" fn net_shutdown(
    state: *mut c_void,
    socket: SocketHandle,
    how: i32,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同 `net_send`。
    let provider = unsafe { &*(state as *const PosixNet) };
    let Some(fd) = provider.fd_of(socket) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = ebadf() };
        return CapStatus::Machine;
    };
    // SAFETY: fd 来自句柄表；how 原样转发。
    let result = unsafe { sys::shutdown(fd, how) };
    if result == 0 {
        CapStatus::Ok
    } else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = last_errno() };
        CapStatus::Machine
    }
}

/// `setsockopt(sock, level, name, value)`：值按**裸字节**转发（整数选项由内核按 `int` 解释）。
#[allow(unsafe_code)]
extern "C" fn net_setsockopt(
    state: *mut c_void,
    socket: SocketHandle,
    level: i32,
    name: i32,
    value: *const u8,
    value_len: usize,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同 `net_send`。
    let provider = unsafe { &*(state as *const PosixNet) };
    let Some(fd) = provider.fd_of(socket) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = ebadf() };
        return CapStatus::Machine;
    };
    // SAFETY: 调用方按 vtable 契约给出 `value`／`value_len`。
    let bytes = if value_len == 0 {
        &[][..]
    } else {
        unsafe { core::slice::from_raw_parts(value, value_len) }
    };
    // SAFETY: fd 来自句柄表；值缓冲活到调用结束。
    let result = unsafe {
        sys::setsockopt(
            fd,
            level,
            name,
            bytes.as_ptr().cast::<c_void>(),
            bytes.len() as u32,
        )
    };
    if result == 0 {
        CapStatus::Ok
    } else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = last_errno() };
        CapStatus::Machine
    }
}

/// `socket(family, type, proto)`（`SPEC-capabilities.md` §9.2）：申请一枚 socket `fd`。
#[allow(unsafe_code)]
extern "C" fn net_socket(
    state: *mut c_void,
    family: i32,
    ty: i32,
    proto: i32,
    out: *mut SocketHandle,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: provider 状态由 `vtable()` 的 `state` 给出，且比 vtable 活得久。
    let provider = unsafe { &*(state as *const PosixNet) };
    // SAFETY: 上面那个生 provider 的契约；三个整数参数原样转发给内核。
    let raw = unsafe { sys::socket(family, ty, proto) };
    if raw < 0 {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = last_errno() };
        return CapStatus::Machine;
    }
    // SAFETY: `raw` 是刚由 `socket(2)` 交回、且尚未交给别人的 fd。
    let owned = unsafe { OwnedFd::from_raw_fd(raw) };
    let handle = provider.insert(owned);
    // SAFETY: 出参由调用方提供。
    unsafe { *out = handle };
    CapStatus::Ok
}

/// `socketpair(family, type, proto)`（`CP-38`）：返回**一对** socket 能力（local-only，无地址）。
///
/// 两个 `fd` 都由内核在本调用内建好；任一失败则**两者都不写**（调用方按 `Machine` 处理）。
#[allow(unsafe_code)]
extern "C" fn net_socketpair(
    state: *mut c_void,
    family: i32,
    ty: i32,
    proto: i32,
    out_a: *mut SocketHandle,
    out_b: *mut SocketHandle,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: provider 状态由 `vtable()` 的 `state` 给出，且比 vtable 活得久。
    let provider = unsafe { &*(state as *const PosixNet) };
    let mut fds: [RawFd; 2] = [-1; 2];
    // SAFETY: `fds` 是长度 2 的可写缓冲；family／type／proto 原样转发给内核
    // （`AF_INET` 一类 v1 不支持的族由内核回真实机器错误，不在这里编错误类别，`CP-6`）。
    let result = unsafe { sys::socketpair(family, ty, proto, fds.as_mut_ptr()) };
    if result < 0 {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = last_errno() };
        return CapStatus::Machine;
    }
    // SAFETY: 两个 fd 都是刚由 `socketpair(2)` 交回、尚未交给别人的所有权。
    let (owned_a, owned_b) = unsafe {
        (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))
    };
    let a = provider.insert(owned_a);
    let b = provider.insert(owned_b);
    // SAFETY: 出参由调用方提供。
    unsafe {
        *out_a = a;
        *out_b = b;
    }
    CapStatus::Ok
}

/// `send(sock, buf)`（`SPEC-capabilities.md` §9.2）：返回实际发出的字节数。
#[allow(unsafe_code)]
extern "C" fn net_send(
    state: *mut c_void,
    socket: SocketHandle,
    buffer: *const u8,
    len: usize,
    out_sent: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同上。
    let provider = unsafe { &*(state as *const PosixNet) };
    let Some(fd) = provider.fd_of(socket) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = ebadf() };
        return CapStatus::Machine;
    };
    // SAFETY: 调用方按 vtable 契约给出 `buffer`／`len`（`SPEC-c-abi.md` 的出参约定）。
    let bytes = if len == 0 {
        &[][..]
    } else {
        unsafe { core::slice::from_raw_parts(buffer, len) }
    };
    loop {
        // SAFETY: `fd` 由上面的句柄表给出（单线程口径见模块文档）；`bytes` 活到调用结束。
        let written = unsafe {
            sys::send(fd, bytes.as_ptr().cast::<c_void>(), bytes.len(), MSG_NOSIGNAL)
        };
        if written < 0 {
            let errno = last_errno();
            if errno == eintr() {
                continue;
            }
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
        // SAFETY: 出参由调用方提供。
        unsafe { *out_sent = written as usize };
        return CapStatus::Ok;
    }
}

/// `recv(sock, n)`（`SPEC-capabilities.md` §9.2）：返回实际收到的字节数。
#[allow(unsafe_code)]
extern "C" fn net_recv(
    state: *mut c_void,
    socket: SocketHandle,
    buffer: *mut u8,
    capacity: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同上。
    let provider = unsafe { &*(state as *const PosixNet) };
    let Some(fd) = provider.fd_of(socket) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = ebadf() };
        return CapStatus::Machine;
    };
    if capacity == 0 {
        // SAFETY: 出参由调用方提供。
        unsafe { *out_len = 0 };
        return CapStatus::Ok;
    }
    loop {
        // SAFETY: 调用方按 vtable 契约给出可写 `buffer`／`capacity`；`fd` 同上。
        let received = unsafe { sys::recv(fd, buffer.cast::<c_void>(), capacity, 0) };
        if received < 0 {
            let errno = last_errno();
            if errno == eintr() {
                continue;
            }
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
        // SAFETY: 出参由调用方提供。
        unsafe { *out_len = received as usize };
        return CapStatus::Ok;
    }
}

/// `poll(fds, timeout_ns)`（`SPEC-capabilities.md` §9.2）：返回**就绪集合**（真 `poll(2)`）。
///
/// 只接受 `net` 域句柄（VM 侧已分流其它域，见模块文档）；未知／已关句柄 ⇒ `EBADF`。
#[allow(unsafe_code)]
extern "C" fn net_poll(
    state: *mut c_void,
    fds: *const pyawa_capabilities::net::PollFd,
    count: usize,
    timeout_ns: i64,
    out: *mut pyawa_capabilities::net::PollFd,
    out_capacity: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: provider 状态由 `vtable()` 的 `state` 给出，且比 vtable 活得久。
    let provider = unsafe { &*(state as *const PosixNet) };
    // SAFETY: 调用方按 vtable 契约给出 `count` 项的只读 `fds`（`SPEC-c-abi.md` 的出入参约定）。
    let entries: &[pyawa_capabilities::net::PollFd] = if count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(fds, count) }
    };
    let mut kernel: Vec<KernelPollFd> = Vec::with_capacity(count);
    for entry in entries {
        let Some(fd) = provider.fd_of(entry.handle) else {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = ebadf() };
            return CapStatus::Machine;
        };
        kernel.push(KernelPollFd {
            fd,
            events: entry.events as i16,
            revents: 0,
        });
    }
    // 截止时刻只在"有限等待"时存在；`EINTR` 重试时按它重算剩余时间 ✓。
    let deadline = (timeout_ns > 0).then(|| {
        std::time::Instant::now() + std::time::Duration::from_nanos(timeout_ns as u64)
    });
    let mut timeout = timeout_ns_to_ms(timeout_ns);
    loop {
        // SAFETY: `kernel` 是长度 `count` 的可写缓冲（fd 由本 provider 的句柄表给出）。
        let ready = unsafe {
            sys::poll(
                kernel.as_mut_ptr(),
                kernel.len() as core::ffi::c_ulong,
                timeout,
            )
        };
        if ready < 0 {
            let errno = last_errno();
            if errno == eintr() {
                if let Some(deadline) = deadline {
                    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                    let remaining_ns = remaining.as_nanos().min(i64::MAX as u128) as i64;
                    timeout = timeout_ns_to_ms(remaining_ns);
                }
                continue;
            }
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
        // **两段式出参**：总数给 `out_len`，只写 `min(总数, 容量)` 项（输入序，同 fs 的 listdir）。
        let total = kernel.iter().filter(|entry| entry.revents != 0).count();
        // SAFETY: 出参由调用方提供。
        unsafe { *out_len = total };
        let writable = total.min(out_capacity);
        if writable > 0 {
            // SAFETY: 调用方按 vtable 契约给出至少 `out_capacity` 项的可写 `out`。
            let out_entries = unsafe { core::slice::from_raw_parts_mut(out, writable) };
            let mut written = 0usize;
            for (index, entry) in kernel.iter().enumerate() {
                if entry.revents == 0 || written >= writable {
                    continue;
                }
                out_entries[written] = pyawa_capabilities::net::PollFd {
                    handle: entries[index].handle,
                    events: entries[index].events,
                    revents: i32::from(entry.revents),
                };
                written += 1;
            }
        }
        return CapStatus::Ok;
    }
}

/// `timeout_ns` ⇒ `poll(2)` 的毫秒（**向上取整**：不许比请求更早返回；`< 0` ⇒ 无限）。
pub(crate) fn timeout_ns_to_ms(timeout_ns: i64) -> i32 {
    if timeout_ns < 0 {
        return -1;
    }
    let millis = timeout_ns / 1_000_000 + i64::from(timeout_ns % 1_000_000 != 0);
    millis.min(i64::from(i32::MAX)) as i32
}

/// `close(handle)`（`CP-17`：释放，**必须幂等**）—— 已关／未知句柄也返回成功。
#[allow(unsafe_code)]
extern "C" fn net_close(
    state: *mut c_void,
    socket: SocketHandle,
    _errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同上。
    let provider = unsafe { &*(state as *const PosixNet) };
    let taken = provider
        .sockets
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&socket.0);
    if let Some(owned) = taken {
        // 显式落一次 `close(2)`（不让"释放"依赖 `Drop` 的时机——`CP-17` 的语义是此刻释放）。
        let raw = owned.as_raw_fd();
        // SAFETY: 这个 fd 由 `owned` 独占持有；调用后立刻 `forget` 所有权（否则会二次 close）。
        unsafe {
            sys::close(raw);
        }
        core::mem::forget(owned);
    }
    CapStatus::Ok
}

