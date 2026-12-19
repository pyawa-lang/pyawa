// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `listen(sock, backlog)`。
#[allow(unsafe_code)]
pub(crate) extern "C" fn net_listen(
    state: *mut c_void,
    socket: SocketHandle,
    backlog: i32,
    errno_out: *mut i32,
) -> CapStatus {
    if let Err(errno) = wsa_startup() {
        write_errno(errno_out, errno);
        return CapStatus::Machine;
    }
    // SAFETY: 同 `net_socket`。
    let provider = unsafe { &*(state as *const WindowsNet) };
    let Some(fd) = provider.fd_of(socket) else {
        write_errno(errno_out, errno_named("EBADF"));
        return CapStatus::Machine;
    };
    // SAFETY: `fd` 来自句柄表；`backlog` 原样转发（负值在 WinSock 上按默认处理）。
    let result = unsafe { sys::listen(fd, backlog) };
    if result == 0 {
        CapStatus::Ok
    } else {
        write_errno(errno_out, last_wsa_errno());
        CapStatus::Machine
    }
}

/// `accept(sock)` ⇒ 新 socket 能力 ＋ 地址（**两段式**出参，同 `net_posix`）。
///
/// 地址用 128B `SOCKADDR_STORAGE` 收（IPv4／IPv6 都够），按内核回填的族解成 6B／18B 线格式
/// （`CP-39`／`CP-47`）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn net_accept(
    state: *mut c_void,
    socket: SocketHandle,
    out_socket: *mut SocketHandle,
    out_family: *mut i32,
    out_addr: *mut u8,
    out_capacity: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    if let Err(errno) = wsa_startup() {
        write_errno(errno_out, errno);
        return CapStatus::Machine;
    }
    // SAFETY: 同 `net_socket`。
    let provider = unsafe { &*(state as *const WindowsNet) };
    let Some(fd) = provider.fd_of(socket) else {
        write_errno(errno_out, errno_named("EBADF"));
        return CapStatus::Machine;
    };
    let mut storage = SockaddrStorage::zeroed();
    loop {
        let mut length = SockaddrStorage::capacity();
        // SAFETY: `storage`（128B）与 `length` 是本函数持有的可写出参；内核最多写 `length` 字节。
        let raw = unsafe {
            sys::accept(fd, storage.as_mut_ptr(), &mut length)
        };
        if raw == INVALID_SOCKET {
            let errno = last_wsa_errno();
            if is_eintr(errno) {
                continue;
            }
            write_errno(errno_out, errno);
            return CapStatus::Machine;
        }
        let decoded = sockaddr_from_kernel(&storage, length);
        let (canonical_family, wire) = match decoded {
            Ok(value) => value,
            Err(errno) => {
                // 不应发生（内核只会回 2／23）；刚收下的 socket 必须关掉，不能泄漏。
                // SAFETY: `raw` 是刚由 `accept` 创建、尚未交给句柄表。
                unsafe { sys::closesocket(raw) };
                write_errno(errno_out, errno);
                return CapStatus::Machine;
            }
        };
        let handle = provider.insert(raw);
        write_out(out_socket, handle);
        write_out(out_family, canonical_family);
        return write_sockaddr_out(&wire, out_addr, out_capacity, out_len);
    }
}

/// `getsockname(sock)` ⇒ 本地地址（**两段式**出参）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn net_getsockname(
    state: *mut c_void,
    socket: SocketHandle,
    out_family: *mut i32,
    out_addr: *mut u8,
    out_capacity: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    if let Err(errno) = wsa_startup() {
        write_errno(errno_out, errno);
        return CapStatus::Machine;
    }
    // SAFETY: 同 `net_socket`。
    let provider = unsafe { &*(state as *const WindowsNet) };
    let Some(fd) = provider.fd_of(socket) else {
        write_errno(errno_out, errno_named("EBADF"));
        return CapStatus::Machine;
    };
    let mut storage = SockaddrStorage::zeroed();
    let mut length = SockaddrStorage::capacity();
    // SAFETY: `storage`（128B）与 `length` 是本函数持有的可写出参；内核最多写 `length` 字节。
    let result = unsafe { sys::getsockname(fd, storage.as_mut_ptr(), &mut length) };
    if result != 0 {
        write_errno(errno_out, last_wsa_errno());
        return CapStatus::Machine;
    }
    match sockaddr_from_kernel(&storage, length) {
        Ok((canonical_family, wire)) => {
            write_out(out_family, canonical_family);
            write_sockaddr_out(&wire, out_addr, out_capacity, out_len)
        }
        Err(errno) => {
            write_errno(errno_out, errno);
            CapStatus::Machine
        }
    }
}

/// `getpeername(sock)` ⇒ 对端地址（**两段式**出参）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn net_getpeername(
    state: *mut c_void,
    socket: SocketHandle,
    out_family: *mut i32,
    out_addr: *mut u8,
    out_capacity: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    if let Err(errno) = wsa_startup() {
        write_errno(errno_out, errno);
        return CapStatus::Machine;
    }
    // SAFETY: 同 `net_socket`。
    let provider = unsafe { &*(state as *const WindowsNet) };
    let Some(fd) = provider.fd_of(socket) else {
        write_errno(errno_out, errno_named("EBADF"));
        return CapStatus::Machine;
    };
    let mut storage = SockaddrStorage::zeroed();
    let mut length = SockaddrStorage::capacity();
    // SAFETY: `storage`（128B）与 `length` 是本函数持有的可写出参；内核最多写 `length` 字节。
    let result = unsafe { sys::getpeername(fd, storage.as_mut_ptr(), &mut length) };
    if result != 0 {
        write_errno(errno_out, last_wsa_errno());
        return CapStatus::Machine;
    }
    match sockaddr_from_kernel(&storage, length) {
        Ok((canonical_family, wire)) => {
            write_out(out_family, canonical_family);
            write_sockaddr_out(&wire, out_addr, out_capacity, out_len)
        }
        Err(errno) => {
            write_errno(errno_out, errno);
            CapStatus::Machine
        }
    }
}

/// `shutdown(sock, how)`：`SHUT_RD=0`／`SHUT_WR=1`／`SHUT_RDWR=2` 与 WinSock
/// `SD_RECEIVE`／`SD_SEND`／`SD_BOTH` **同值** ⇒ 原样转发。
#[allow(unsafe_code)]
pub(crate) extern "C" fn net_shutdown(
    state: *mut c_void,
    socket: SocketHandle,
    how: i32,
    errno_out: *mut i32,
) -> CapStatus {
    if let Err(errno) = wsa_startup() {
        write_errno(errno_out, errno);
        return CapStatus::Machine;
    }
    // SAFETY: 同 `net_socket`。
    let provider = unsafe { &*(state as *const WindowsNet) };
    let Some(fd) = provider.fd_of(socket) else {
        write_errno(errno_out, errno_named("EBADF"));
        return CapStatus::Machine;
    };
    // SAFETY: `fd` 来自句柄表；`how` 两套 ABI 同值，原样转发。
    let result = unsafe { sys::shutdown(fd, how) };
    if result == 0 {
        CapStatus::Ok
    } else {
        write_errno(errno_out, last_wsa_errno());
        CapStatus::Machine
    }
}

/// `send(sock, buf)` ⇒ 实际发出的字节数。
#[allow(unsafe_code)]
pub(crate) extern "C" fn net_send(
    state: *mut c_void,
    socket: SocketHandle,
    buffer: *const u8,
    len: usize,
    out_sent: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    if let Err(errno) = wsa_startup() {
        write_errno(errno_out, errno);
        return CapStatus::Machine;
    }
    // SAFETY: 同 `net_socket`。
    let provider = unsafe { &*(state as *const WindowsNet) };
    let Some(fd) = provider.fd_of(socket) else {
        write_errno(errno_out, errno_named("EBADF"));
        return CapStatus::Machine;
    };
    if buffer.is_null() && len > 0 {
        write_errno(errno_out, errno_named("EFAULT"));
        return CapStatus::Machine;
    }
    // WinSock 的 `send` 长度是 `int`；超过 `i32::MAX` 不可能一次发完 ⇒ 如实拒绝（`EINVAL`）。
    let Ok(length) = i32::try_from(len) else {
        write_errno(errno_out, errno_named("EINVAL"));
        return CapStatus::Machine;
    };
    loop {
        // SAFETY: 调用方按 vtable 契约给出 `buffer`／`len`（`len == 0` 时指针可为任意值，
        // 上面已在 `len > 0` 时判空）；缓冲在调用期间有效。
        let written = unsafe { sys::send(fd, buffer, length, 0) };
        if written < 0 {
            let errno = last_wsa_errno();
            if is_eintr(errno) {
                continue;
            }
            write_errno(errno_out, errno);
            return CapStatus::Machine;
        }
        write_out(out_sent, written as usize);
        return CapStatus::Ok;
    }
}

/// `recv(sock, n)` ⇒ 实际收到的字节数。
#[allow(unsafe_code)]
pub(crate) extern "C" fn net_recv(
    state: *mut c_void,
    socket: SocketHandle,
    buffer: *mut u8,
    capacity: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    if let Err(errno) = wsa_startup() {
        write_errno(errno_out, errno);
        return CapStatus::Machine;
    }
    // SAFETY: 同 `net_socket`。
    let provider = unsafe { &*(state as *const WindowsNet) };
    let Some(fd) = provider.fd_of(socket) else {
        write_errno(errno_out, errno_named("EBADF"));
        return CapStatus::Machine;
    };
    if capacity == 0 {
        write_out(out_len, 0);
        return CapStatus::Ok;
    }
    if buffer.is_null() {
        write_errno(errno_out, errno_named("EFAULT"));
        return CapStatus::Machine;
    }
    let Ok(length) = i32::try_from(capacity) else {
        write_errno(errno_out, errno_named("EINVAL"));
        return CapStatus::Machine;
    };
    loop {
        // SAFETY: 调用方按 vtable 契约给出可写 `buffer`／`capacity`（上面已判空）。
        let received = unsafe { sys::recv(fd, buffer, length, 0) };
        if received < 0 {
            let errno = last_wsa_errno();
            if is_eintr(errno) {
                continue;
            }
            write_errno(errno_out, errno);
            return CapStatus::Machine;
        }
        write_out(out_len, received as usize);
        return CapStatus::Ok;
    }
}

/// `setsockopt(sock, level, name, value)`：POSIX 选项号 ⇒ Winsock 选项号（见模块文档）。
///
/// 超时选项按 Win32 `DWORD` 毫秒位传值；其余值按裸字节转发（布尔/整数选项由 Winsock 按 `int` 解释）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn net_setsockopt(
    state: *mut c_void,
    socket: SocketHandle,
    level: i32,
    name: i32,
    value: *const u8,
    value_len: usize,
    errno_out: *mut i32,
) -> CapStatus {
    if let Err(errno) = wsa_startup() {
        write_errno(errno_out, errno);
        return CapStatus::Machine;
    }
    // SAFETY: 同 `net_socket`。
    let provider = unsafe { &*(state as *const WindowsNet) };
    let Some(fd) = provider.fd_of(socket) else {
        write_errno(errno_out, errno_named("EBADF"));
        return CapStatus::Machine;
    };
    // **Proactor 桥（P2）**：`_overlapped` 暴露的是 Winsock 原生选项号（0x700B／0x7010），
    // 不在 guest 侧 POSIX 选项号空间 ⇒ 这两枚单独翻译，不走 `wsa_socket_option`。
    let proactor_context = level == SOL_SOCKET_POSIX
        && (name == SO_UPDATE_ACCEPT_CONTEXT || name == SO_UPDATE_CONNECT_CONTEXT);
    let (win_level, win_name) = if proactor_context {
        (WSA_SOL_SOCKET, name)
    } else {
        let Some(pair) = wsa_socket_option(level, name) else {
            // 不认识的选项**不原样转发**（两套编号不同，转错会静默设错选项）⇒ 如实拒绝。
            write_errno(errno_out, errno_named("ENOPROTOOPT"));
            return CapStatus::Machine;
        };
        pair
    };
    if value.is_null() && value_len > 0 {
        write_errno(errno_out, errno_named("EFAULT"));
        return CapStatus::Machine;
    }
    // SAFETY: 调用方按 vtable 契约给出 `value`／`value_len`（上面在长度非零时判空）。
    let bytes = if value_len == 0 {
        &[][..]
    } else {
        unsafe { core::slice::from_raw_parts(value, value_len) }
    };
    let result = if proactor_context {
        // ACCEPT 上下文：值是按 `@P` 打包的 **provider 句柄**（listener 的 `fileno()`）；
        // Winsock 要原生 `SOCKET` ⇒ 经进程级桥表翻译（与 `_overlapped` 的 `resolve_socket` 同口径）。
        // CONNECT 上下文：按文档传 `optval=NULL, optlen=0`（guest 侧给整数 0，其 4 字节丢弃）。
        let mut packed: Vec<u8> = Vec::new();
        if name == SO_UPDATE_ACCEPT_CONTEXT {
            if bytes.len() < 8 {
                write_errno(errno_out, errno_named("EINVAL"));
                return CapStatus::Machine;
            }
            let mut packed_handle = [0u8; 8];
            packed_handle.copy_from_slice(&bytes[..8]);
            let handle = u64::from_ne_bytes(packed_handle);
            let raw = raw_socket_for_handle(handle as i64).unwrap_or(handle as usize);
            packed.extend_from_slice(&(raw as u64).to_ne_bytes());
        }
        let (optval, optlen) = if packed.is_empty() {
            (core::ptr::null(), 0)
        } else {
            (packed.as_ptr(), packed.len() as i32)
        };
        // SAFETY: optval 要么 NULL，要么指向本函数持有的 8 字节 SOCKET 缓冲（调用期间活着）。
        unsafe { sys::setsockopt(fd, win_level, win_name, optval, optlen) }
    } else if name == SO_RCVTIMEO_POSIX || name == SO_SNDTIMEO_POSIX {
        // 超时：guest 的 int 毫秒 ⇒ Win32 `DWORD` 毫秒（负值夹 0＝不设超时）。
        if bytes.len() < 4 {
            write_errno(errno_out, errno_named("EINVAL"));
            return CapStatus::Machine;
        }
        let millis = i32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]).max(0) as u32;
        // SAFETY: `&millis` 是本函数持有的 4 字节 `DWORD` 缓冲，调用期间活着。
        unsafe {
            sys::setsockopt(
                fd,
                win_level,
                win_name,
                (&millis as *const u32).cast::<u8>(),
                4,
            )
        }
    } else {
        let Ok(optlen) = i32::try_from(bytes.len()) else {
            write_errno(errno_out, errno_named("EINVAL"));
            return CapStatus::Machine;
        };
        // SAFETY: `bytes` 是调用方给的裸字节缓冲，调用期间有效（空切片指针不会被解引用）。
        unsafe { sys::setsockopt(fd, win_level, win_name, bytes.as_ptr(), optlen) }
    };
    if result == 0 {
        CapStatus::Ok
    } else {
        write_errno(errno_out, last_wsa_errno());
        CapStatus::Machine
    }
}

/// `getsockopt(sock, level, name)` ⇒ 值字节（**两段式**出参：`out_len` 回总长、只写
/// `min(总长, 容量)` 字节）。
///
/// `SO_ERROR` 的值是 Winsock 错误码 ⇒ 翻成 POSIX `errno` 数值，与 provider 其它错误同一口径；
/// `SO_TYPE`／缓冲区尺寸／超时两枚的数值语义两套 ABI 一致 ⇒ 原样回。
#[allow(unsafe_code)]
pub(crate) extern "C" fn net_getsockopt(
    state: *mut c_void,
    socket: SocketHandle,
    level: i32,
    name: i32,
    out: *mut u8,
    capacity: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    if let Err(errno) = wsa_startup() {
        write_errno(errno_out, errno);
        return CapStatus::Machine;
    }
    // SAFETY: 同 `net_socket`。
    let provider = unsafe { &*(state as *const WindowsNet) };
    let Some(fd) = provider.fd_of(socket) else {
        write_errno(errno_out, errno_named("EBADF"));
        return CapStatus::Machine;
    };
    let Some((win_level, win_name)) = wsa_socket_option(level, name) else {
        write_errno(errno_out, errno_named("ENOPROTOOPT"));
        return CapStatus::Machine;
    };
    // 16 字节足够容纳本片接的所有选项（int／DWORD）。
    let mut value = [0u8; 16];
    let mut value_len: i32 = value.len() as i32;
    // SAFETY: `value`／`value_len` 是本函数持有的可写出参；Winsock 最多写 16 字节。
    let result = unsafe {
        sys::getsockopt(
            fd,
            win_level,
            win_name,
            value.as_mut_ptr(),
            &mut value_len,
        )
    };
    if result != 0 {
        write_errno(errno_out, last_wsa_errno());
        return CapStatus::Machine;
    }
    let total = usize::try_from(value_len)
        .unwrap_or(0)
        .min(value.len());
    if name == SO_ERROR_POSIX && total >= 4 {
        let code = i32::from_ne_bytes([value[0], value[1], value[2], value[3]]);
        let errno = if code == 0 { 0 } else { wsa_errno(code) };
        value[..4].copy_from_slice(&errno.to_ne_bytes());
    }
    // **两段式出参**：只写 `min(总长, 容量)`，`out_len` 回总长（同 `fs` 的 `readlink`／`listdir`）。
    let written = total.min(capacity);
    if !out.is_null() && written > 0 {
        // SAFETY: `out` 由调用方按 `capacity` 给出；源（局部数组）与目标不重叠。
        unsafe { core::ptr::copy_nonoverlapping(value.as_ptr(), out, written) };
    }
    write_out(out_len, total);
    CapStatus::Ok
}

/// `poll(fds, timeout_ns)`：真 `WSAPoll` ＋ Linux ↔ Winsock 位集翻译（见模块文档）。
///
/// 未知／已关句柄 ⇒ `EBADF`（`CP-18`，同 `net_posix`）；出参**两段式**：`out_len` 回就绪项总数，
/// 只写 `min(总数, 容量)` 项（输入序）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn net_poll(
    state: *mut c_void,
    fds: *const PollFd,
    count: usize,
    timeout_ns: i64,
    out: *mut PollFd,
    out_capacity: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    if let Err(errno) = wsa_startup() {
        write_errno(errno_out, errno);
        return CapStatus::Machine;
    }
    // SAFETY: provider 状态由 `vtable()` 的 `state` 给出，且比 vtable 活得久。
    let provider = unsafe { &*(state as *const WindowsNet) };
    if count > 0 && fds.is_null() {
        write_errno(errno_out, errno_named("EFAULT"));
        return CapStatus::Machine;
    }
    // SAFETY: 调用方按 vtable 契约给出 `count` 项的只读 `fds`（上面已判空）。
    let entries: &[PollFd] = if count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(fds, count) }
    };
    let mut kernel: Vec<WsaPollFd> = Vec::with_capacity(count);
    for entry in entries {
        let Some(fd) = provider.fd_of(entry.handle) else {
            write_errno(errno_out, errno_named("EBADF"));
            return CapStatus::Machine;
        };
        kernel.push(WsaPollFd {
            fd,
            events: wsa_events(entry.events),
            revents: 0,
        });
    }
    if count == 0 {
        // `WSAPoll` 要求至少一个有效 socket（空数组会 `WSAEINVAL`）⇒ 自己做等价睡眠。
        sleep_without_sockets(timeout_ns);
        write_out(out_len, 0);
        return CapStatus::Ok;
    }
    // 截止时刻只在"有限等待"时存在；`EINTR` 重试时按它重算剩余时间（同 `net_posix`）。
    let deadline = (timeout_ns > 0).then(|| {
        std::time::Instant::now() + std::time::Duration::from_nanos(timeout_ns as u64)
    });
    let mut timeout = timeout_ns_to_ms(timeout_ns);
    loop {
        // SAFETY: `kernel` 是长度 `count` 的可写 `WSAPOLLFD` 数组（布局与 WinSock 一致）；
        // 其中 fd 都来自本 provider 的句柄表。
        let ready = unsafe { sys::WSAPoll(kernel.as_mut_ptr(), kernel.len() as u32, timeout) };
        if ready < 0 {
            let errno = last_wsa_errno();
            if is_eintr(errno) {
                if let Some(deadline) = deadline {
                    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                    let remaining_ns = remaining.as_nanos().min(i64::MAX as u128) as i64;
                    timeout = timeout_ns_to_ms(remaining_ns);
                }
                continue;
            }
            write_errno(errno_out, errno);
            return CapStatus::Machine;
        }
        break;
    }
    // `revents` 是 Winsock 位 ⇒ 翻回 Linux 位集；两段式写回（输入序）。
    let mut total = 0usize;
    for entry in kernel.iter_mut() {
        let translated = linux_events(entry.revents);
        entry.revents = translated as i16;
        if translated != 0 {
            total += 1;
        }
    }
    write_out(out_len, total);
    let writable = total.min(out_capacity);
    if writable > 0 {
        // SAFETY: 调用方按 vtable 契约给出至少 `out_capacity` 项的可写 `out`。
        let out_entries = unsafe { core::slice::from_raw_parts_mut(out, writable) };
        let mut written = 0usize;
        for (index, entry) in kernel.iter().enumerate() {
            if entry.revents == 0 {
                continue;
            }
            out_entries[written] = PollFd {
                handle: entries[index].handle,
                events: entries[index].events,
                revents: i32::from(entry.revents),
            };
            written += 1;
            if written >= writable {
                break;
            }
        }
    }
    CapStatus::Ok
}

/// `close(handle)`：从表里取走并 `closesocket`；**已关／未知 ⇒ `Machine` ＋ `EBADF`**（`CP-18`）。
#[allow(unsafe_code)]
/// **`socketpair`**（`CP-38`；`PLAN §12.20` W4 补齐）：Windows 没有 `socketpair(2)` ⇒
/// **loopback TCP 对**模拟（与 CPython 在同一平台的做法同法：只支持 `AF_INET` ＋ `SOCK_STREAM`，
/// 其它族／类型按真实机器语义回 `EAFNOSUPPORT`／`EPROTONOSUPPORT`）。
///
/// 做法：监听 `127.0.0.1:0` → 客户端连接 → accept 出另一端 → 关监听。两端都是**真** Winsock
/// socket（`getsockname`／`select`／`send`／`recv` 全走既有 provider 路径）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn net_socketpair(
    state: *mut c_void,
    af: i32,
    kind: i32,
    protocol: i32,
    first: *mut SocketHandle,
    second: *mut SocketHandle,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同其它槽位（provider 状态由 vtable 的 `state` 给出）。
    let provider = unsafe { &*(state as *const WindowsNet) };
    if first.is_null() || second.is_null() {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = errno_named("EFAULT") };
        return CapStatus::Machine;
    }
    if af != family::AF_INET {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = errno_named("EAFNOSUPPORT") };
        return CapStatus::Machine;
    }
    if kind != socket_type::SOCK_STREAM {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = errno_named("EPROTONOSUPPORT") };
        return CapStatus::Machine;
    }
    let _ = protocol; // TCP 的 protocol＝0／IPPROTO_TCP；Winsock 接受 0
    if let Err(errno) = wsa_startup() {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = errno };
        return CapStatus::Machine;
    }
    let mut created: Vec<usize> = Vec::new();
    let fail = |code: i32, created: &mut Vec<usize>, errno_out: *mut i32| -> CapStatus {
        for socket in created.drain(..) {
            // SAFETY: 这些 socket 都是本函数创建、尚未交出。
            unsafe { sys::closesocket(socket) };
        }
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = wsa_errno(code) };
        CapStatus::Machine
    };
    // SAFETY: `socket(family=AF_INET, type=SOCK_STREAM, proto=0)`。
    let listener = unsafe { sys::socket(family::AF_INET, kind, 0) };
    if listener == INVALID_SOCKET {
        // SAFETY: 无创建的 socket 可回收。
        return fail(unsafe { sys::WSAGetLastError() }, &mut created, errno_out);
    }
    created.push(listener);
    let mut address = SockaddrIn {
        family: family::AF_INET as u16,
        port: port_to_net(0),
        addr: [127, 0, 0, 1],
        zero: [0; 8],
    };
    // SAFETY: `address` 是 16 字节 `SOCKADDR_IN`；监听失败按机器错误回收。
    let bound = unsafe {
        sys::bind(listener, (&raw const address).cast::<u8>(), SOCKADDR_IN_LEN)
    };
    if bound != 0 {
        // SAFETY: 取得本线程最近错误码。
        return fail(unsafe { sys::WSAGetLastError() }, &mut created, errno_out);
    }
    // SAFETY: 同上。
    let listening = unsafe { sys::listen(listener, 1) };
    if listening != 0 {
        // SAFETY: 取得本线程最近错误码。
        return fail(unsafe { sys::WSAGetLastError() }, &mut created, errno_out);
    }
    // **读回内核分配的端口**（`getsockname`）。
    let mut length = SOCKADDR_IN_LEN;
    // SAFETY: `address` 是活局部量、长度如实给出。
    let named = unsafe {
        sys::getsockname(listener, (&raw mut address).cast::<u8>(), &mut length)
    };
    if named != 0 {
        // SAFETY: 取得本线程最近错误码。
        return fail(unsafe { sys::WSAGetLastError() }, &mut created, errno_out);
    }
    // SAFETY: `socket(family=AF_INET, type=SOCK_STREAM, proto=0)`。
    let client = unsafe { sys::socket(family::AF_INET, kind, 0) };
    if client == INVALID_SOCKET {
        // SAFETY: 取得本线程最近错误码。
        return fail(unsafe { sys::WSAGetLastError() }, &mut created, errno_out);
    }
    created.push(client);
    // SAFETY: `address` 是 16 字节 `SOCKADDR_IN`（刚由 `getsockname` 填好端口）。
    let connected = unsafe {
        sys::connect(client, (&raw const address).cast::<u8>(), SOCKADDR_IN_LEN)
    };
    if connected != 0 {
        // SAFETY: 取得本线程最近错误码。
        return fail(unsafe { sys::WSAGetLastError() }, &mut created, errno_out);
    }
    let mut peer_length = SOCKADDR_IN_LEN;
    let mut peer = SockaddrIn {
        family: family::AF_INET as u16,
        port: 0,
        addr: [0; 4],
        zero: [0; 8],
    };
    // SAFETY: 出参是活局部量、长度如实给出。
    let accepted = unsafe {
        sys::accept(
            listener,
            (&raw mut peer).cast::<u8>(),
            &mut peer_length,
        )
    };
    if accepted == INVALID_SOCKET {
        // SAFETY: 取得本线程最近错误码。
        return fail(unsafe { sys::WSAGetLastError() }, &mut created, errno_out);
    }
    created.push(accepted);
    // 监听 socket 不再需要：先关掉（不在句柄表里）。
    // SAFETY: `listener` 是本函数创建、尚未交出的 socket。
    unsafe { sys::closesocket(listener) };
    let _ = created.pop(); // 同上，已手动关闭
    let first_handle = provider.insert(client);
    let second_handle = provider.insert(accepted);
    // SAFETY: 出参由调用方提供。
    unsafe {
        *first = first_handle;
        *second = second_handle;
    }
    CapStatus::Ok
}

#[allow(unsafe_code)]
pub(crate) extern "C" fn net_close(
    state: *mut c_void,
    socket: SocketHandle,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同 `net_socket`。
    let provider = unsafe { &*(state as *const WindowsNet) };
    let taken = provider
        .sockets
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&socket.0);
    let Some(raw) = taken else {
        // `CP-18`：已关／未知句柄 ⇒ 机器错误（见模块文档第 2 条：与 `net_posix` 的幂等 `Ok` 不同，
        // 幂等由 VM 实例能力表的释放路径保证）。
        write_errno(errno_out, errno_named("EBADF"));
        return CapStatus::Machine;
    };
    if let Some(map) = raw_sockets().as_mut() {
        map.remove(&socket.0);
    }
    // SAFETY: `raw` 由句柄表独占持有，取出后立即关闭（不会二次 close）。
    let result = unsafe { sys::closesocket(raw) };
    if result != 0 {
        write_errno(errno_out, last_wsa_errno());
        return CapStatus::Machine;
    }
    CapStatus::Ok
}
