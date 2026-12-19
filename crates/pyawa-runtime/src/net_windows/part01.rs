// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub(crate) const WSA_VERSION: u16 = 0x0202;
/// Winsock 的无效 socket 哨兵 `INVALID_SOCKET`（`(SOCKET)(~0)`）。
pub(crate) const INVALID_SOCKET: usize = usize::MAX;
/// `WSADATA` 出参缓冲的字节数：真结构 x64 上 408B、x86 上 400B ⇒ 512B ＋ 8 字节对齐足够。
pub(crate) const WSA_DATA_BYTES: usize = 512;
/// WinSock `SOCKADDR_IN` 的字节数（`bind`／`connect` 的 IPv4 地址长度）。
pub(crate) const SOCKADDR_IN_LEN: i32 = 16;
/// WinSock `SOCKADDR_IN6` 的字节数（IPv6 地址长度；`CP-47` 的 16B 地址 ＋ 2B 端口 ＋ flowinfo/scope）。
pub(crate) const SOCKADDR_IN6_LEN: i32 = 28;
/// Winsock 的 `AF_INET6` 数值（**23**）：guest／canonical 是 10（`CP-47`），必须映射。
pub(crate) const WSA_AF_INET6: i32 = 23;

// --------------------------------------------------------------------------- //
// POSIX（guest 侧）选项号：与 `pyawa-stdlib` `_socket_module` 的常量表同一口径
// --------------------------------------------------------------------------- //

/// `SOL_SOCKET`（POSIX 取值；`_socket_module` 的常量表）。
pub(crate) const SOL_SOCKET_POSIX: i32 = 1;
/// `SO_REUSEADDR`（POSIX 取值）。
pub(crate) const SO_REUSEADDR_POSIX: i32 = 2;
/// `SO_TYPE`（POSIX 取值）。
pub(crate) const SO_TYPE_POSIX: i32 = 3;
/// `SO_ERROR`（POSIX 取值）。
pub(crate) const SO_ERROR_POSIX: i32 = 4;
/// `SO_SNDBUF`（POSIX 取值）。
pub(crate) const SO_SNDBUF_POSIX: i32 = 7;
/// `SO_RCVBUF`（POSIX 取值）。
pub(crate) const SO_RCVBUF_POSIX: i32 = 8;
/// `SO_RCVTIMEO`（POSIX 取值）。
pub(crate) const SO_RCVTIMEO_POSIX: i32 = 20;
/// `SO_SNDTIMEO`（POSIX 取值）。
pub(crate) const SO_SNDTIMEO_POSIX: i32 = 21;
/// `IPPROTO_TCP`（POSIX 取值；与 Winsock 同值）。
pub(crate) const IPPROTO_TCP_POSIX: i32 = 6;
/// `TCP_NODELAY`（POSIX 取值；与 Winsock 同值）。
pub(crate) const TCP_NODELAY_POSIX: i32 = 1;
/// `IPPROTO_IPV6`（POSIX 取值；与 Winsock 同值 41）。
pub(crate) const IPPROTO_IPV6_POSIX: i32 = 41;
/// `IPV6_V6ONLY`（POSIX 取值 26；Winsock 是 **27**）。
pub(crate) const IPV6_V6ONLY_POSIX: i32 = 26;

// --------------------------------------------------------------------------- //
// Winsock 选项号（`winsock2.h`）：与 POSIX 编号**不同**，必须翻译
// --------------------------------------------------------------------------- //

/// Winsock `SOL_SOCKET`（`0xFFFF`，不是 POSIX 的 `1`）。
pub(crate) const WSA_SOL_SOCKET: i32 = 0xFFFF;
/// Winsock `SO_REUSEADDR`。
pub(crate) const WSA_SO_REUSEADDR: i32 = 0x0004;
/// Winsock `SO_SNDBUF`。
pub(crate) const WSA_SO_SNDBUF: i32 = 0x1001;
/// Winsock `SO_RCVBUF`。
pub(crate) const WSA_SO_RCVBUF: i32 = 0x1002;
/// Winsock `SO_SNDTIMEO`（值是 `DWORD` 毫秒）。
pub(crate) const WSA_SO_SNDTIMEO: i32 = 0x1005;
/// Winsock `SO_RCVTIMEO`（值是 `DWORD` 毫秒）。
pub(crate) const WSA_SO_RCVTIMEO: i32 = 0x1006;
/// Winsock `SO_ERROR`。
pub(crate) const WSA_SO_ERROR: i32 = 0x1007;
/// Winsock `SO_TYPE`。
pub(crate) const WSA_SO_TYPE: i32 = 0x1008;
/// Winsock `IPV6_V6ONLY`（**27**；POSIX 是 26）。
///
/// `Lib/asyncio/base_events.py:1619-1624` 的 `start_server("::1")` 依赖它；编号不翻译会把
/// 26 当成别的 IPv6 选项。
pub(crate) const WSA_IPV6_V6ONLY: i32 = 27;
/// **Proactor 桥（P2）**：`_overlapped.SO_UPDATE_ACCEPT_CONTEXT` 的 Winsock 取值。
///
/// `Lib/asyncio/windows_events.py:559` 在 `AcceptEx` 完成后调用
/// `conn.setsockopt(socket.SOL_SOCKET, _overlapped.SO_UPDATE_ACCEPT_CONTEXT, struct.pack('@P', listener.fileno()))`；
/// 值里的 listener 是 **provider 句柄**，这里要翻成原生 `SOCKET` 再转给 Winsock。
pub(crate) const SO_UPDATE_ACCEPT_CONTEXT: i32 = 0x700B;
/// **Proactor 桥（P2）**：`_overlapped.SO_UPDATE_CONNECT_CONTEXT` 的 Winsock 取值。
///
/// `Lib/asyncio/windows_events.py:602` 在 `ConnectEx` 完成后调用；Winsock 要 `optval=NULL, optlen=0`。
pub(crate) const SO_UPDATE_CONNECT_CONTEXT: i32 = 0x7010;

// --------------------------------------------------------------------------- //
// Winsock poll 位（`winsock2.h`）：语义与 Linux 同名位一样，**数值不同**
// --------------------------------------------------------------------------- //

/// Winsock `POLLERR`（`0x0001`；Linux 的是 `0x008`）。
pub(crate) const WSA_POLLERR: i16 = 0x0001;
/// Winsock `POLLHUP`（`0x0002`；Linux 的是 `0x010`）。
pub(crate) const WSA_POLLHUP: i16 = 0x0002;
/// Winsock `POLLNVAL`（`0x0004`）。
pub(crate) const WSA_POLLNVAL: i16 = 0x0004;
/// Winsock `POLLWRNORM`（`0x0010`；对应 Linux `POLLOUT=0x004`）。
pub(crate) const WSA_POLLWRNORM: i16 = 0x0010;
/// Winsock `POLLRDNORM`（`0x0100`；对应 Linux `POLLIN=0x001`）。
pub(crate) const WSA_POLLRDNORM: i16 = 0x0100;
/// Winsock `POLLRDBAND`（`0x0200`；带外数据，本实现归到可读）。
pub(crate) const WSA_POLLRDBAND: i16 = 0x0200;

// --------------------------------------------------------------------------- //
// ws2_32 FFI
// --------------------------------------------------------------------------- //

/// `WSAStartup` 的出参缓冲（**不透明**）：真 `WSADATA` 是 x64 408B／x86 400B，
/// 取 512B ＋ 8 字节对齐即可容纳（不依赖字段布局，避免手抄结构体出错）。
#[repr(C, align(8))]
pub(crate) struct WsaData {
    pub(crate) bytes: [u8; WSA_DATA_BYTES],
}

/// 内核 `SOCKADDR_IN`（`winsock2.h`；16 字节）。
///
/// `port` 用整数存**网络序**（见 [`port_to_net`]）：在 x86/x64 这类小端宿主上，
/// 写进去的数值内存形态就是大端字节序；`addr` 直接用字节数组，避开主机字节序。
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SockaddrIn {
    /// `sin_family`（`AF_INET` ＝ 2）。
    pub(crate) family: u16,
    /// `sin_port`（网络字节序的数值，见 [`port_to_net`]）。
    pub(crate) port: u16,
    /// `sin_addr`（4 字节地址）。
    pub(crate) addr: [u8; 4],
    /// `sin_zero`（填充）。
    pub(crate) zero: [u8; 8],
}

// `SOCKADDR_IN` 是 16 字节；WinSock 的 `bind`／`connect` 按这个长度收 IPv4 地址。
const _: () = assert!(core::mem::size_of::<SockaddrIn>() == SOCKADDR_IN_LEN as usize);

/// 内核 `SOCKADDR_IN6`（`winsock2.h`；**28 字节**；`CP-47`）。
///
/// `sin6_family` 是 **Winsock 的 23**（不是 canonical 的 10）；`sin6_port` 与 IPv4 一样存
/// **网络序的数值**；`sin6_flowinfo`／`sin6_scope_id` 不在 v1 ⇒ 置 0（link-local 另立条款）。
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SockaddrIn6 {
    /// `sin6_family`（Winsock `AF_INET6` ＝ 23）。
    pub(crate) family: u16,
    /// `sin6_port`（网络字节序的数值，见 [`port_to_net`]）。
    pub(crate) port: u16,
    /// `sin6_flowinfo`（v1 不带 ⇒ 0）。
    pub(crate) flowinfo: u32,
    /// `sin6_addr`（16 字节地址，网络序原样）。
    pub(crate) addr: [u8; 16],
    /// `sin6_scope_id`（v1 不带 ⇒ 0）。
    pub(crate) scope_id: u32,
}

const _: () = assert!(core::mem::size_of::<SockaddrIn6>() == SOCKADDR_IN6_LEN as usize);

/// 出参方向（`bind`／`connect`）的地址：按族二选一（`CP-39`／`CP-47`）。
#[derive(Clone, Copy)]
pub(crate) enum Sockaddr {
    /// IPv4（`SOCKADDR_IN`，16B）。
    V4(SockaddrIn),
    /// IPv6（`SOCKADDR_IN6`，28B）。
    V6(SockaddrIn6),
}

impl Sockaddr {
    /// 交给 Winsock 的地址指针（活到调用返回）。
    pub(crate) fn  as_ptr(&self) -> *const u8 {
        match self {
            Sockaddr::V4(value) => (value as *const SockaddrIn).cast::<u8>(),
            Sockaddr::V6(value) => (value as *const SockaddrIn6).cast::<u8>(),
        }
    }

    /// 交给 Winsock 的地址长度（16／28）。
    pub(crate) fn  len(&self) -> i32 {
        match self {
            Sockaddr::V4(_) => SOCKADDR_IN_LEN,
            Sockaddr::V6(_) => SOCKADDR_IN6_LEN,
        }
    }
}

/// WinSock 通用地址缓冲（`SOCKADDR_STORAGE` 的 128B 子集）：`accept`／`getsockname`／
/// `getpeername` 的出参统一用它接，再按内核回填的 `sa_family`（2／23）判族。
///
/// 只用 16B 缓冲接 IPv6 会被 `WSAEFAULT` 或截断（`CP-47`：IPv6 是 28B）。
#[repr(C, align(8))]
pub(crate) struct SockaddrStorage {
    /// 128B 原始缓冲（`SOCKADDR_STORAGE`；本实现不解释前 2 字节以外的布局）。
    pub(crate) bytes: [u8; 128],
}

impl SockaddrStorage {
    /// 全零缓冲（内核只按族写前 16／28B）。
    pub(crate) fn  zeroed() -> Self {
        Self { bytes: [0u8; 128] }
    }

    /// 交给内核的可写指针。
    pub(crate) fn  as_mut_ptr(&mut self) -> *mut u8 {
        self.bytes.as_mut_ptr()
    }

    /// 交给内核的缓冲长度（`SOCKADDR_STORAGE` 的 128）。
    pub(crate) fn  capacity() -> i32 {
        128
    }
}

const _: () = assert!(core::mem::size_of::<SockaddrStorage>() == 128);

/// Winsock `WSAPOLLFD`（`SOCKET fd; SHORT events; SHORT revents;`）。
///
/// x64 上 `SOCKET` 是 8 字节 ⇒ C 结构 16 字节（含尾部填充），Rust `#[repr(C)]` 同布局。
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct WsaPollFd {
    /// `SOCKET`（`usize`）。
    pub(crate) fd: usize,
    /// 关心的事件（**Winsock 位**，见模块文档）。
    pub(crate) events: i16,
    /// 发生的事件（**Winsock 位**，出参）。
    pub(crate) revents: i16,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(core::mem::size_of::<WsaPollFd>() == 16);
#[cfg(target_pointer_width = "32")]
const _: () = assert!(core::mem::size_of::<WsaPollFd>() == 8);

// --------------------------------------------------------------------------- //
// errno
// --------------------------------------------------------------------------- //

/// 按名字取宿主 `errno` 数值（`CM-20`：表的唯一真相在 `pyawa-abi`）。
pub(crate) fn errno_named(name: &str) -> i32 {
    pyawa_abi::platform_errno::HOST_ERRNO
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, value)| *value as i32)
        .unwrap_or(0)
}

/// Winsock 错误码 ⇒ POSIX `errno` 数值（至少覆盖 `SPEC-capabilities.md` §9.2 的网络错误面）。
pub(crate) fn wsa_errno(code: i32) -> i32 {
    let name = match code {
        // `WSAEINTR`
        10004 => "EINTR",
        // `WSAEBADF`
        10009 => "EBADF",
        // `WSAEACCES`
        10013 => "EACCES",
        // `WSAEFAULT`
        10014 => "EFAULT",
        // `WSAEINVAL`
        10022 => "EINVAL",
        // `WSAEMFILE`
        10024 => "EMFILE",
        // `WSAEWOULDBLOCK`
        10035 => "EWOULDBLOCK",
        // `WSAENOTSOCK`
        10038 => "ENOTSOCK",
        // `WSAEMSGSIZE`
        10040 => "EMSGSIZE",
        // `WSAENOPROTOOPT`
        10042 => "ENOPROTOOPT",
        // `WSAEPROTONOSUPPORT`
        10043 => "EPROTONOSUPPORT",
        // `WSAEAFNOSUPPORT`
        10047 => "EAFNOSUPPORT",
        // `WSAEADDRINUSE`
        10048 => "EADDRINUSE",
        // `WSAEADDRNOTAVAIL`
        10049 => "EADDRNOTAVAIL",
        // `WSAENETUNREACH`
        10051 => "ENETUNREACH",
        // `WSAECONNABORTED`
        10053 => "ECONNABORTED",
        // `WSAECONNRESET`
        10054 => "ECONNRESET",
        // `WSAENOBUFS`
        10055 => "ENOBUFS",
        // `WSAENOTCONN`
        10057 => "ENOTCONN",
        // `WSAESHUTDOWN`
        10058 => "ESHUTDOWN",
        // `WSAETIMEDOUT`
        10060 => "ETIMEDOUT",
        // `WSAECONNREFUSED`
        10061 => "ECONNREFUSED",
        // `WSAEHOSTUNREACH`
        10065 => "EHOSTUNREACH",
        // 其余一律 `EIO`（`CP-5` 只承诺"机器错误"这一态，不编造更精确的语义）。
        _ => "EIO",
    };
    errno_named(name)
}

/// 本线程最近一次 Winsock 错误 ⇒ POSIX `errno`（**紧跟失败调用**调用才有意义）。
#[allow(unsafe_code)]
pub(crate) fn last_wsa_errno() -> i32 {
    // SAFETY: `WSAGetLastError` 无参数、只读本线程的 Winsock 错误状态。
    let code = unsafe { sys::WSAGetLastError() };
    wsa_errno(code)
}

/// 是否 `EINTR`（`connect`／`accept`／`send`／`recv`／`poll` 的重试口径同 `net_posix`）。
pub(crate) fn is_eintr(errno: i32) -> bool {
    errno == errno_named("EINTR")
}

/// 写 `errno_out`（`CP-5`：机器错误走这条通道）。
#[allow(unsafe_code)]
pub(crate) fn write_errno(errno_out: *mut i32, errno: i32) {
    // SAFETY: 出参由调用方按 vtable 契约提供（非空）。
    unsafe { *errno_out = errno };
}

/// 写一个 `Copy` 出参（`SocketHandle`／`usize`／`i32` 等）。
#[allow(unsafe_code)]
pub(crate) fn write_out<T>(out: *mut T, value: T) {
    // SAFETY: 出参由调用方按 vtable 契约提供（非空、对 `T` 对齐）。
    unsafe { *out = value };
}

// --------------------------------------------------------------------------- //
// WSAStartup（进程内一次）与地址转换
// --------------------------------------------------------------------------- //

/// `WSAStartup`：`OnceLock` 保证**进程内只做一次**；失败时缓存错误码，之后每次调用都按机器错误回报。
#[allow(unsafe_code)]
pub(crate) fn wsa_startup() -> Result<(), i32> {
    static STATE: OnceLock<Result<(), i32>> = OnceLock::new();
    *STATE.get_or_init(|| {
        let mut data = WsaData { bytes: [0u8; WSA_DATA_BYTES] };
        // SAFETY: `data` 是 ≥ `sizeof(WSADATA)` 且 8 字节对齐的可写缓冲；版本号是 WS2.2。
        let code = unsafe { sys::WSAStartup(WSA_VERSION, data.bytes.as_mut_ptr().cast()) };
        if code == 0 {
            Ok(())
        } else {
            // `WSAStartup` 失败时返回值本身就是错误码（不保证设置 last error）。
            Err(wsa_errno(code))
        }
    })
}

/// 主机字节序端口 ⇒ 网络字节序（写进 [`SockaddrIn::port`] 的数值）。
///
/// 小端宿主上 `port.to_be()` 会让这个 `u16` 的**内存字节**变成大端 ⇒ 正是 `sin_port` 要的线格式。
pub(crate) fn port_to_net(port: u16) -> u16 {
    port.to_be()
}

/// guest（canonical，`CP-47`）族号 ⇒ Winsock 族号；不支持的族返回 `None`。
///
/// **10 ≠ 23**：IPv6 的 guest／线格式族号是 POSIX 的 10，Winsock 的 `AF_INET6` 是 23，必须映射。
pub(crate) fn winsock_family_of_guest(af: i32) -> Option<i32> {
    match af {
        family::AF_INET => Some(family::AF_INET),
        family::AF_INET6 => Some(WSA_AF_INET6),
        _ => None,
    }
}

/// `CP-39`／`CP-47` 的 v1 线格式 ⇒ WinSock `SOCKADDR_IN`／`SOCKADDR_IN6`。
///
/// 族分派：2 ⇒ 16B（线格式 6B）、10 ⇒ 28B（线格式 18B）；其它族按真实机器语义回
/// `EAFNOSUPPORT`（`CP-6`）；长度与族不符回 `EINVAL`。
#[allow(unsafe_code)]
pub(crate) fn sockaddr_of(af: i32, addr: *const u8, addr_len: usize) -> Result<Sockaddr, i32> {
    if addr.is_null() {
        return Err(errno_named("EINVAL"));
    }
    match af {
        family::AF_INET => {
            if addr_len != SOCKADDR_V1_IPV4_LEN {
                return Err(errno_named("EINVAL"));
            }
            // SAFETY: 上面已判空且长度恰为 v1 IPv4 线长度；调用方按 vtable 契约保证缓冲在调用期间有效。
            let wire = unsafe { core::slice::from_raw_parts(addr, addr_len) };
            let Some((address, port)) = decode_ipv4(wire) else {
                return Err(errno_named("EINVAL"));
            };
            Ok(Sockaddr::V4(SockaddrIn {
                family: family::AF_INET as u16,
                port: port_to_net(port),
                addr: address,
                zero: [0; 8],
            }))
        }
        family::AF_INET6 => {
            if addr_len != SOCKADDR_V1_IPV6_LEN {
                return Err(errno_named("EINVAL"));
            }
            // SAFETY: 同上（长度恰为 v1.1 IPv6 线长度）。
            let wire = unsafe { core::slice::from_raw_parts(addr, addr_len) };
            let Some((address, port)) = decode_ipv6(wire) else {
                return Err(errno_named("EINVAL"));
            };
            Ok(Sockaddr::V6(SockaddrIn6 {
                family: WSA_AF_INET6 as u16,
                port: port_to_net(port),
                // `CP-47`：`flowinfo`／`scope_id` 不在 v1 ⇒ 0（link-local 另立条款）。
                flowinfo: 0,
                addr: address,
                scope_id: 0,
            }))
        }
        _ => Err(errno_named("EAFNOSUPPORT")),
    }
}

/// 内核回填的 `SOCKADDR_STORAGE` ⇒ `(canonical 族号, `CP-39`／`CP-47` 线格式字节)`。
///
/// 族按内核写的 `sa_family` 判（2 ＝ IPv4、23 ＝ Winsock IPv6）⇒ `out_family` 回 canonical 2／10。
/// 未知族／长度不足按机器错误拒绝（不静默截断）。
pub(crate) fn sockaddr_from_kernel(storage: &SockaddrStorage, length: i32) -> Result<(i32, Vec<u8>), i32> {
    if length < 2 {
        return Err(errno_named("EINVAL"));
    }
    let family_raw = u16::from_ne_bytes([storage.bytes[0], storage.bytes[1]]);
    match i32::from(family_raw) {
        family::AF_INET => {
            if length < SOCKADDR_IN_LEN {
                return Err(errno_named("EINVAL"));
            }
            let mut address = [0u8; 4];
            address.copy_from_slice(&storage.bytes[4..8]);
            let port = u16::from_be_bytes([storage.bytes[2], storage.bytes[3]]);
            Ok((family::AF_INET, encode_ipv4(address, port).to_vec()))
        }
        WSA_AF_INET6 => {
            if length < SOCKADDR_IN6_LEN {
                return Err(errno_named("EINVAL"));
            }
            let mut address = [0u8; 16];
            address.copy_from_slice(&storage.bytes[8..24]);
            let port = u16::from_be_bytes([storage.bytes[2], storage.bytes[3]]);
            Ok((family::AF_INET6, encode_ipv6(address, port).to_vec()))
        }
        _ => Err(errno_named("EAFNOSUPPORT")),
    }
}

/// 线格式字节 ⇒ 出参（**两段式**：只写 `min(总长, 容量)`，`out_len` 回总长）。
#[allow(unsafe_code)]
pub(crate) fn write_sockaddr_out(
    wire: &[u8],
    out: *mut u8,
    capacity: usize,
    out_len: *mut usize,
) -> CapStatus {
    let written = wire.len().min(capacity);
    if !out.is_null() && written > 0 {
        // SAFETY: `out` 由调用方按 `capacity` 给出；源（局部缓冲）与目标不重叠。
        unsafe { core::ptr::copy_nonoverlapping(wire.as_ptr(), out, written) };
    }
    // SAFETY: 出参由调用方提供。
    unsafe { *out_len = wire.len() };
    CapStatus::Ok
}

/// `timeout_ns` ⇒ `WSAPoll` 的毫秒（**向上取整**：不许比请求更早返回；`< 0` ⇒ 无限）。
pub(crate) fn timeout_ns_to_ms(timeout_ns: i64) -> i32 {
    if timeout_ns < 0 {
        return -1;
    }
    let millis = timeout_ns / 1_000_000 + i64::from(timeout_ns % 1_000_000 != 0);
    millis.min(i64::from(i32::MAX)) as i32
}

/// `count == 0` 的 `poll`（`WSAPoll` 不接受空数组）⇒ 等价睡眠：`< 0` 无限、`0` 立即、`> 0` 毫秒。
pub(crate) fn sleep_without_sockets(timeout_ns: i64) {
    if timeout_ns < 0 {
        // POSIX `poll(NULL, 0, -1)` 是无限等待；Windows 没有可被信号打断的睡眠面 ⇒ 分片睡
        // （如实记：本路径不可被唤醒，与 POSIX 的 `EINTR` 语义有差，见模块文档第 4 条）。
        loop {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    let millis = timeout_ns_to_ms(timeout_ns);
    if millis > 0 {
        std::thread::sleep(std::time::Duration::from_millis(millis as u64));
    }
}

// --------------------------------------------------------------------------- //
// poll 位集翻译（Linux `poll(2)` ↔ Winsock）
// --------------------------------------------------------------------------- //

/// Linux `poll(2)` 事件位 ⇒ Winsock 事件位（进参）。
///
/// `POLLPRI` 与 `POLLERR`／`POLLHUP`／`POLLNVAL` **不置**：前者 Microsoft Winsock provider 不支持，
/// 后三者是"总是汇报"的出参条件，进参置了没有意义。
pub(crate) fn wsa_events(events: i32) -> i16 {
    let mut win = 0i16;
    if events & Instance::POLLIN != 0 {
        // 普通数据归 `POLLRDNORM`；不置 `POLLRDBAND`（带外数据本片不请求）。
        win |= WSA_POLLRDNORM;
    }
    if events & Instance::POLLOUT != 0 {
        win |= WSA_POLLWRNORM;
    }
    win
}

/// Winsock `revents` ⇒ Linux `poll(2)` 事件位（出参）。
pub(crate) fn linux_events(win_revents: i16) -> i32 {
    let mut events = 0;
    if win_revents & WSA_POLLRDNORM != 0 || win_revents & WSA_POLLRDBAND != 0 {
        events |= Instance::POLLIN;
    }
    if win_revents & WSA_POLLWRNORM != 0 {
        events |= Instance::POLLOUT;
    }
    if win_revents & WSA_POLLERR != 0 {
        events |= Instance::POLLERR;
    }
    if win_revents & WSA_POLLHUP != 0 {
        events |= Instance::POLLHUP;
    }
    if win_revents & WSA_POLLNVAL != 0 {
        events |= Instance::POLLNVAL;
    }
    events
}

// --------------------------------------------------------------------------- //
// 选项翻译（POSIX 选项号 ⇒ Winsock 选项号）
// --------------------------------------------------------------------------- //

/// POSIX（guest 侧）`(level, optname)` ⇒ Winsock `(level, optname)`；不认识的选项返回 `None`
/// （调用方按 `ENOPROTOOPT` 如实拒绝，**不原样转发**，见模块文档）。
pub(crate) fn wsa_socket_option(level: i32, name: i32) -> Option<(i32, i32)> {
    match level {
        SOL_SOCKET_POSIX => match name {
            SO_REUSEADDR_POSIX => Some((WSA_SOL_SOCKET, WSA_SO_REUSEADDR)),
            SO_TYPE_POSIX => Some((WSA_SOL_SOCKET, WSA_SO_TYPE)),
            SO_ERROR_POSIX => Some((WSA_SOL_SOCKET, WSA_SO_ERROR)),
            SO_SNDBUF_POSIX => Some((WSA_SOL_SOCKET, WSA_SO_SNDBUF)),
            SO_RCVBUF_POSIX => Some((WSA_SOL_SOCKET, WSA_SO_RCVBUF)),
            SO_SNDTIMEO_POSIX => Some((WSA_SOL_SOCKET, WSA_SO_SNDTIMEO)),
            SO_RCVTIMEO_POSIX => Some((WSA_SOL_SOCKET, WSA_SO_RCVTIMEO)),
            _ => None,
        },
        // `TCP_NODELAY` 在两套 ABI 里同值（1），`IPPROTO_TCP` 也同值（6）。
        IPPROTO_TCP_POSIX => match name {
            TCP_NODELAY_POSIX => Some((IPPROTO_TCP_POSIX, TCP_NODELAY_POSIX)),
            _ => None,
        },
        // `IPPROTO_IPV6` 同值（41），但 `IPV6_V6ONLY` 的编号不同（26 ⇒ 27）。
        IPPROTO_IPV6_POSIX => match name {
            IPV6_V6ONLY_POSIX => Some((IPPROTO_IPV6_POSIX, WSA_IPV6_V6ONLY)),
            _ => None,
        },
        _ => None,
    }
}

// --------------------------------------------------------------------------- //
// provider 状态
// --------------------------------------------------------------------------- //

/// `net` 域的 Windows provider 状态：句柄表（`CP-17`：`close` 即释放）。
///
/// 句柄号段从 **3** 起（同 `fs`／`net_posix` 的标准流约定：`0` 无效、`1`／`2` 留标准流）。
/// **Proactor 桥（P2）**：不透明句柄 ⇒ 原生 WinSock `SOCKET`。
///
/// `_socket.fileno()` 给的是 provider 句柄；`_overlapped.WSARecv` 需要原生 SOCKET。
/// 句柄号用**进程级**计数器保证跨实例唯一，桥表只为这一层服务，不改变脚本可见的 fd 语义。
pub(crate) static NEXT_SOCKET_HANDLE: AtomicU64 = AtomicU64::new(3);
pub(crate) static RAW_SOCKETS: Mutex<Option<HashMap<u64, usize>>> = Mutex::new(None);

pub(crate) fn raw_sockets() -> std::sync::MutexGuard<'static, Option<HashMap<u64, usize>>> {
    RAW_SOCKETS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 把 `_socket.fileno()` 的 provider 句柄解析成原生 SOCKET（读 `_overlapped.WSARecv` 用）。
pub fn raw_socket_for_handle(handle: i64) -> Option<usize> {
    let handle = u64::try_from(handle).ok()?;
    raw_sockets().as_ref().and_then(|map| map.get(&handle).copied())
}

pub struct WindowsNet {
    /// 不透明句柄 ⇒ WinSock `SOCKET`。
    pub(crate) sockets: Mutex<HashMap<u64, usize>>,
}

impl WindowsNet {
    /// 新建一个 provider（句柄从 **3** 起）。
    pub fn new() -> Self {
        Self {
            sockets: Mutex::new(HashMap::new()),
        }
    }

    /// 当前**打开着**的句柄数（`CP-17`／`CP-19` 的残留观察面；测试与诊断用）。
    pub fn open_handle_count(&self) -> usize {
        self.sockets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    /// 本 provider 的 vtable（`CP-30`／`AB-39`：`version` ＝ `PA_ABI_VERSION`，`state` 指回自己）。
    ///
    /// **调用方必须保证** `self` 活得比该 vtable 久（组合根里泄漏到进程末，见 `lib.rs`）。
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
            getsockopt: Some(net_getsockopt),
            setsockopt: Some(net_setsockopt),
            poll: Some(net_poll),
            // **`CP-38`**：Windows 没有 `socketpair(2)` ⇒ loopback TCP 对模拟（与参照实现同法）。
            socketpair: Some(net_socketpair),
            close: Some(net_close),
        }
    }

    /// 句柄 ⇒ 原始 `SOCKET`；**已关／未知 ⇒ `None`**（`CP-18` 的 `EBADF` 形状由调用方给）。
    pub(crate) fn  fd_of(&self, handle: SocketHandle) -> Option<usize> {
        self.sockets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&handle.0)
            .copied()
    }

    /// 收下一枚新 `SOCKET`，返回不透明句柄（`CP-31` 的句柄号段见模块文档）。
    pub(crate) fn  insert(&self, socket: usize) -> SocketHandle {
        let handle = NEXT_SOCKET_HANDLE.fetch_add(1, Ordering::Relaxed);
        self.sockets
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(handle, socket);
        raw_sockets()
            .get_or_insert_with(HashMap::new)
            .insert(handle, socket);
        SocketHandle(handle)
    }
}

impl Default for WindowsNet {
    fn default() -> Self {
        Self::new()
    }
}

// --------------------------------------------------------------------------- //
// 槽位实现（逐条对齐 net_posix.rs）
// --------------------------------------------------------------------------- //

/// `socket(af, type, proto)`：接受 `AF_INET`／`AF_INET6` ＋ `SOCK_STREAM`（v1.1 的 TCP 面）。
///
/// 族号是 canonical（`CP-47`）⇒ 进 Winsock 前必须映射（10 ⇒ 23）；其它族／类型**如实拒绝**
/// （`EAFNOSUPPORT`／`EPROTONOSUPPORT`），不假装成功（`CP-6`）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn net_socket(
    state: *mut c_void,
    af: i32,
    ty: i32,
    proto: i32,
    out: *mut SocketHandle,
    errno_out: *mut i32,
) -> CapStatus {
    if let Err(errno) = wsa_startup() {
        write_errno(errno_out, errno);
        return CapStatus::Machine;
    }
    let Some(win_af) = winsock_family_of_guest(af) else {
        write_errno(errno_out, errno_named("EAFNOSUPPORT"));
        return CapStatus::Machine;
    };
    if ty != socket_type::SOCK_STREAM {
        write_errno(errno_out, errno_named("EPROTONOSUPPORT"));
        return CapStatus::Machine;
    }
    // `SOCK_STREAM` 的数值与 Winsock 同值（1）⇒ 原样转发；族号经上一步映射；`proto` 交给内核判定。
    // SAFETY: 三个整数原样转发给 Winsock；不涉及 Rust 引用。
    let raw = unsafe { sys::socket(win_af, ty, proto) };
    if raw == INVALID_SOCKET {
        write_errno(errno_out, last_wsa_errno());
        return CapStatus::Machine;
    }
    // SAFETY: provider 状态由 `vtable()` 的 `state` 给出，且比 vtable 活得久。
    let provider = unsafe { &*(state as *const WindowsNet) };
    write_out(out, provider.insert(raw));
    CapStatus::Ok
}

/// `bind(sock, af, addr)`：`CP-39`／`CP-47` 线格式 ⇒ 真 `bind`（族分派，IPv6 28B）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn net_bind(
    state: *mut c_void,
    socket: SocketHandle,
    af: i32,
    addr: *const u8,
    addr_len: usize,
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
    let sockaddr = match sockaddr_of(af, addr, addr_len) {
        Ok(value) => value,
        Err(errno) => {
            write_errno(errno_out, errno);
            return CapStatus::Machine;
        }
    };
    // SAFETY: `sockaddr` 是有效的 WinSock `SOCKADDR_IN`／`SOCKADDR_IN6`（16／28B），调用期间活着。
    let result = unsafe { sys::bind(fd, sockaddr.as_ptr(), sockaddr.len()) };
    if result == 0 {
        CapStatus::Ok
    } else {
        write_errno(errno_out, last_wsa_errno());
        CapStatus::Machine
    }
}

/// `connect(sock, af, addr)`：`CP-39`／`CP-47` 线格式 ⇒ 真 `connect`（族分派，IPv6 28B）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn net_connect(
    state: *mut c_void,
    socket: SocketHandle,
    af: i32,
    addr: *const u8,
    addr_len: usize,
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
    let sockaddr = match sockaddr_of(af, addr, addr_len) {
        Ok(value) => value,
        Err(errno) => {
            write_errno(errno_out, errno);
            return CapStatus::Machine;
        }
    };
    loop {
        // SAFETY: 同 `net_bind`；`EINTR` 重试口径同 `net_posix`。
        let result = unsafe { sys::connect(fd, sockaddr.as_ptr(), sockaddr.len()) };
        if result == 0 {
            return CapStatus::Ok;
        }
        let errno = last_wsa_errno();
        if is_eintr(errno) {
            continue;
        }
        write_errno(errno_out, errno);
        return CapStatus::Machine;
    }
}

