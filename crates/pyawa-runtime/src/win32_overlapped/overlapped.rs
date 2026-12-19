// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
#[allow(unsafe_code)]
pub(crate) fn overlapped_read_file_into(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "Overlapped.ReadFileInto", kwargs)?;
    let (this, rest) = split_self(instance, bound, args)?;
    let handle = int_arg(instance, "Overlapped.ReadFileInto", rest, 0)? as HandleRaw;
    let buffer = arg(instance, "Overlapped.ReadFileInto", rest, 1)?;
    let data = instance.bytes_like_value(buffer).ok_or_else(|| {
        instance.raise_builtin_error("TypeError", "ReadFileInto 需要 bytes-like 对象")
    })?;
    let memory = overlapped_ptr(instance, this)?;
    // SAFETY: memory 来自 Box，存活到 Close。
    let memory = unsafe { &mut *memory };
    let mut read = vec![0u8; data.len()];
    let mut transferred = 0u32;
    let ok = unsafe {
        sys::ReadFile(
            handle,
            read.as_mut_ptr().cast::<c_void>(),
            read.len() as u32,
            &mut transferred,
            &mut memory.raw,
        )
    };
    if ok == 0 {
        let code = last_error();
        if code == 109 {
            // 同 CPython `do_ReadFile`：同步 ERROR_BROKEN_PIPE 抛 BrokenPipeError，
            // 由 `asyncio` 的 `except BrokenPipeError` 当 EOF（见 `raise_broken_pipe`）。
            return Err(raise_broken_pipe(instance));
        }
        if code != 997 {
            return Err(raise_win(instance, code));
        }
    } else {
        // ReadFile 同步完成：Proactor 不会再收到完成包，必须把 pending 置假，
        // 否则 `_register` 会永远等一个不会到来的 IOCP 包。
        memory.completed = Some(transferred);
    }
    // 目标 buffer 由本 Overlapped 持有到 getresult/Close；新增一份引用。
    unsafe { instance.incref_object(buffer.as_ptr()) };
    memory.buffer = read;
    memory.handle = handle;
    memory.kind = 5;
    memory.target = Some(buffer);
    set_bool_attr(instance, this, "pending", memory.completed.is_none());
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_write_file(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "Overlapped.WriteFile", kwargs)?;
    let (this, rest) = split_self(instance, bound, args)?;
    let handle = int_arg(instance, "Overlapped.WriteFile", rest, 0)? as HandleRaw;
    let data = arg(instance, "Overlapped.WriteFile", rest, 1)?;
    let bytes = instance.bytes_like_value(data).ok_or_else(|| {
        instance.raise_builtin_error("TypeError", "WriteFile 需要 bytes-like 对象")
    })?;
    let memory = overlapped_ptr(instance, this)?;
    // SAFETY: 同上。
    let memory = unsafe { &mut *memory };
    let mut transferred = 0u32;
    let ok = unsafe {
        sys::WriteFile(
            handle,
            bytes.as_ptr().cast::<c_void>(),
            bytes.len() as u32,
            &mut transferred,
            &mut memory.raw,
        )
    };
    if ok == 0 {
        let code = last_error();
        if code != 997 {
            return Err(raise_win(instance, code));
        }
    }
    memory.buffer = bytes;
    memory.handle = handle;
    memory.kind = 2;
    set_bool_attr(instance, this, "pending", true);
    Ok(instance.new_none())
}

pub(crate) const SIO_GET_EXTENSION_FUNCTION_POINTER: u32 = 0xC800_0006;
/// `WSAID_CONNECTEX` = `{25A207B9-DDF3-4660-8EE9-76E58C74063E}` 的 **GUID 内存布局**
/// （`Data1`／`Data2`／`Data3` 小端，`Data4` 原序；`mswsock.h`、ReactOS 与 Wine 头文件同一份）。
///
/// **不能按名字 `GetProcAddress("ConnectEx")`**：`ConnectEx` 不是 `mswsock.dll` 的具名
/// 导出（`WSAID_*` 只保证经 `WSAIoctl` 取）；标准取法见 CPython
/// `Modules/overlapped.c` 的 `initialize_function_pointers`。
pub(crate) const WSAID_CONNECTEX: [u8; 16] = [
    0xb9, 0x07, 0xa2, 0x25, 0xf3, 0xdd, 0x60, 0x46,
    0x8e, 0xe9, 0x76, 0xe5, 0x8c, 0x74, 0x06, 0x3e,
];

pub(crate) static CONNECTEX_FN: std::sync::OnceLock<usize> = std::sync::OnceLock::new();

/// `SIO_GET_EXTENSION_FUNCTION_POINTER` 取扩展函数指针（`Err` 是 `WSAGetLastError`）。
#[allow(unsafe_code)]
pub(crate) fn extension_fn(socket: HandleRaw, guid: &[u8; 16]) -> Result<usize, i32> {
    let mut pointer: usize = 0;
    let mut returned: u32 = 0;
    // SAFETY: guid/pointer 都是活局部量；SIO_GET_EXTENSION_FUNCTION_POINTER 输出函数指针。
    let rc = unsafe {
        winsock::WSAIoctl(
            socket,
            SIO_GET_EXTENSION_FUNCTION_POINTER,
            guid.as_ptr() as *mut c_void,
            guid.len() as u32,
            (&mut pointer as *mut usize).cast::<c_void>(),
            core::mem::size_of::<usize>() as u32,
            &mut returned,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
        )
    };
    if rc == 0 && pointer != 0 {
        Ok(pointer)
    } else {
        // SAFETY: 无参；WSAIoctl 失败时错误码在线程本地。
        Err(unsafe { winsock::WSAGetLastError() })
    }
}

/// 取 `ConnectEx` 指针（进程内取一次后缓存）。
///
/// 先用调用方给的客户端 socket 取；失败再用一枚临时 `AF_INET/SOCK_STREAM/IPPROTO_TCP`
/// socket 取（与 CPython `initialize_function_pointers` 同法；扩展函数指针与 socket
/// 实例无关，任一枚同族 socket 都行）。两条都失败时把 `WSAGetLastError` 一起报出去，
/// 不猜、不静默给假值。
#[allow(unsafe_code)]
pub(crate) fn connect_ex_pointer(socket: HandleRaw) -> Result<usize, String> {
    if let Some(pointer) = CONNECTEX_FN.get() {
        return Ok(*pointer);
    }
    let mut codes = Vec::new();
    match extension_fn(socket, &WSAID_CONNECTEX) {
        Ok(pointer) => {
            let _ = CONNECTEX_FN.set(pointer);
            return Ok(pointer);
        }
        Err(code) => codes.push(code),
    }
    let probe = unsafe { winsock::socket(2, 1, 6) };
    if probe == usize::MAX || probe == 0 {
        return Err(format!(
            "mswsock!ConnectEx 不可用（WSAIoctl 错误码 {codes:?}；临时 socket 创建失败）"
        ));
    }
    let from_probe = extension_fn(probe as HandleRaw, &WSAID_CONNECTEX);
    // SAFETY: probe 由上面的 socket() 新建，未移交他人。
    unsafe { winsock::closesocket(probe) };
    match from_probe {
        Ok(pointer) => {
            let _ = CONNECTEX_FN.set(pointer);
            Ok(pointer)
        }
        Err(code) => {
            codes.push(code);
            Err(format!("mswsock!ConnectEx 不可用（WSAIoctl 错误码 {codes:?}）"))
        }
    }
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_bind_local(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    // **模块级函数**（`_overlapped.BindLocal(sock, family)`）：`asyncio` 在 `ConnectEx`
    // 之前先本地绑定；CPython 同名函数直接收 `(SOCKET, family)`，没有 self。
    no_kwargs(instance, "_overlapped.BindLocal", kwargs)?;
    let handle = int_arg(instance, "_overlapped.BindLocal", args, 0)?;
    let guest_family = optional_int(instance, "_overlapped.BindLocal", args, 1, 2)? as i32;
    let socket = resolve_socket(handle);
    // guest 族号是 canonical（`AF_INET6`＝10，`CP-47`）⇒ `sa_family` 必须写 Winsock 的 2／23。
    // 不映射会让 IPv6 绑定报 `WSAEAFNOSUPPORT`，而 asyncio 只吞 `WSAEINVAL`，极难定位。
    let Some(win_family) = winsock_family_of_guest(guest_family) else {
        // 未知族按真实机器语义回 Winsock 的 `WSAEAFNOSUPPORT`（10047）。
        return Err(raise_win(instance, 10047));
    };
    // 与 CPython 同法：`SOCKADDR_STORAGE`（128 字节）全零，只填 `sa_family` ⇒
    // 通配地址 + 端口 0，IPv4/IPv6 都走同一条路径。
    let mut address = [0u8; 128];
    address[..2].copy_from_slice(&win_family.to_ne_bytes());
    // SAFETY: address 是活局部量，长度 128。
    let rc = unsafe {
        winsock::bind(socket as usize, address.as_ptr(), address.len() as i32)
    };
    if rc != 0 {
        // SAFETY: 无参；bind 失败时错误码在线程本地。
        let code = unsafe { winsock::WSAGetLastError() };
        return Err(raise_win(instance, code as u32));
    }
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_accept_ex(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "Overlapped.AcceptEx", kwargs)?;
    let (this, rest) = split_self(instance, bound, args)?;
    let listener = resolve_socket(int_arg(instance, "Overlapped.AcceptEx", rest, 0)?);
    let accept = resolve_socket(int_arg(instance, "Overlapped.AcceptEx", rest, 1)?);
    let memory = overlapped_ptr(instance, this)?;
    // SAFETY: memory 来自 Box，存活到 Close。
    let memory = unsafe { &mut *memory };
    // `AcceptEx` 的地址区 = local(256) ＋ remote(256)：IPv6 的 `SOCKADDR_IN6` 只有 **28B**
    // （`CP-47`），512B 缓冲对 v4／v6 都够，**不要**按 IPv4 的 16B 缩。
    let mut buffer = vec![0u8; 2 * 256];
    let mut transferred = 0u32;
    let ok = unsafe {
        mswsock::AcceptEx(
            listener,
            accept,
            buffer.as_mut_ptr().cast::<c_void>(),
            0,
            256,
            256,
            &mut transferred,
            &mut memory.raw,
        )
    };
    if ok == 0 {
        let code = unsafe { winsock::WSAGetLastError() };
        if code != 997 {
            return Err(raise_win(instance, code as u32));
        }
    }
    memory.buffer = buffer;
    memory.handle = listener;
    memory.kind = 6;
    set_bool_attr(instance, this, "pending", true);
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_connect_ex(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "Overlapped.ConnectEx", kwargs)?;
    let (this, rest) = split_self(instance, bound, args)?;
    let socket = resolve_socket(int_arg(instance, "Overlapped.ConnectEx", rest, 0)?);
    let address = arg(instance, "Overlapped.ConnectEx", rest, 1)?;
    let parts = instance
        .tuple_items(address)
        .or_else(|| instance.list_items(address))
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "ConnectEx 的 address 要是 (host, port)"))?;
    let host = parts.first().and_then(|value| instance.text_of(*value)).ok_or_else(|| {
        instance.raise_builtin_error("TypeError", "ConnectEx 的 host 要是 str")
    })?;
    let port = parts.get(1).and_then(|value| instance.int_value(*value)).ok_or_else(|| {
        instance.raise_builtin_error("TypeError", "ConnectEx 的 port 要是整数")
    })? as u16;
    // 字面量判族与 CPython `_overlapped.parse_address` 同法：先 IPv4、再 IPv6。
    // IPv6 地址是 4 元组 `(host, port, flowinfo, scopeid)`（`CP-47`：v1 不带它们 ⇒ 默认 0）。
    let address = if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        ConnectSockaddr::V4(SockaddrIn {
            family: family::AF_INET as u16,
            port: port.to_be(),
            addr: ip.octets(),
            zero: [0; 8],
        })
    } else if let Ok(ip) = host.parse::<std::net::Ipv6Addr>() {
        let flowinfo = optional_int(instance, "Overlapped.ConnectEx", &parts, 2, 0)?;
        let scope_id = optional_int(instance, "Overlapped.ConnectEx", &parts, 3, 0)?;
        if !(0..=u32::MAX as i64).contains(&flowinfo) || !(0..=u32::MAX as i64).contains(&scope_id) {
            return Err(instance.raise_builtin_error("OverflowError", "IPv6 flowinfo/scopeid 越界"));
        }
        ConnectSockaddr::V6(SockaddrIn6 {
            family: WSA_AF_INET6,
            port: port.to_be(),
            flowinfo: flowinfo as u32,
            addr: ip.octets(),
            scope_id: scope_id as u32,
        })
    } else {
        return Err(instance.raise_builtin_error("OSError", "ConnectEx 只接了 IPv4／IPv6 字面量"));
    };
    let memory = overlapped_ptr(instance, this)?;
    // SAFETY: memory 来自 Box，存活到 Close。
    let memory = unsafe { &mut *memory };
    let mut transferred = 0u32;
    let pointer = connect_ex_pointer(socket).map_err(|detail| {
        instance.raise_builtin_error("OSError", &detail)
    })?;
    type ConnectExFn = unsafe extern "system" fn(
        HandleRaw,
        *const c_void,
        i32,
        *mut c_void,
        u32,
        *mut u32,
        *mut OverlappedInner,
    ) -> i32;
    // SAFETY: pointer 来自 `WSAIoctl(SIO_GET_EXTENSION_FUNCTION_POINTER)` 取出的 ConnectEx。
    let connect_ex: ConnectExFn = unsafe { core::mem::transmute(pointer) };
    let ok = unsafe {
        connect_ex(
            socket,
            address.as_ptr(),
            address.len(),
            core::ptr::null_mut(),
            0,
            &mut transferred,
            &mut memory.raw,
        )
    };
    if ok == 0 {
        let code = unsafe { winsock::WSAGetLastError() };
        if code != 997 {
            return Err(raise_win(instance, code as u32));
        }
    }
    memory.handle = socket;
    memory.kind = 7;
    set_bool_attr(instance, this, "pending", true);
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_wsa_recv(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "Overlapped.WSARecv", kwargs)?;
    let (this, rest) = split_self(instance, bound, args)?;
    let handle = int_arg(instance, "Overlapped.WSARecv", rest, 0)?;
    let size = int_arg(instance, "Overlapped.WSARecv", rest, 1)?;
    let flags = optional_int(instance, "Overlapped.WSARecv", rest, 2, 0)? as u32;
    if size < 0 || size > u32::MAX as i64 {
        return Err(instance.raise_builtin_error("OverflowError", "WSARecv 的 size 越界"));
    }
    let memory = overlapped_ptr(instance, this)?;
    // SAFETY: memory 来自 Box，存活到 Close。
    let memory = unsafe { &mut *memory };
    let mut buffer = vec![0u8; size as usize];
    let mut wsa = WsaBuf { len: size as u32, buf: buffer.as_mut_ptr() };
    let mut transferred = 0u32;
    let mut recv_flags = flags;
    let ok = unsafe {
        winsock::WSARecv(
            resolve_socket(handle),
            &mut wsa,
            1,
            &mut transferred,
            &mut recv_flags,
            &mut memory.raw,
            core::ptr::null_mut(),
        )
    };
    if ok != 0 {
        // SAFETY: 无参；WSA 错误码在线程本地。
        let code = unsafe { winsock::WSAGetLastError() };
        if code == 109 {
            return Err(raise_broken_pipe(instance));
        }
        if code != 997 && code != 10035 {
            return Err(raise_win(instance, code as u32));
        }
    }
    memory.buffer = buffer;
    memory.handle = resolve_socket(handle);
    memory.kind = 3;
    set_bool_attr(instance, this, "pending", true);
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_wsa_recv_into(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "Overlapped.WSARecvInto", kwargs)?;
    let (this, rest) = split_self(instance, bound, args)?;
    let handle = int_arg(instance, "Overlapped.WSARecvInto", rest, 0)?;
    let target = arg(instance, "Overlapped.WSARecvInto", rest, 1)?;
    let flags = optional_int(instance, "Overlapped.WSARecvInto", rest, 2, 0)? as u32;
    let size = instance.bytes_like_value(target).map(|bytes| bytes.len());
    let size = size.ok_or_else(|| {
        instance.raise_builtin_error("TypeError", "WSARecvInto 需要可写 bytes-like 对象")
    })?;
    let memory = overlapped_ptr(instance, this)?;
    // SAFETY: memory 来自 Box，存活到 Close。
    let memory = unsafe { &mut *memory };
    let mut buffer = vec![0u8; size];
    let mut wsa = WsaBuf { len: size as u32, buf: buffer.as_mut_ptr() };
    let mut transferred = 0u32;
    let mut recv_flags = flags;
    let ok = unsafe {
        winsock::WSARecv(
            resolve_socket(handle),
            &mut wsa,
            1,
            &mut transferred,
            &mut recv_flags,
            &mut memory.raw,
            core::ptr::null_mut(),
        )
    };
    if ok != 0 {
        // SAFETY: 无参；WSA 错误码在线程本地。
        let code = unsafe { winsock::WSAGetLastError() };
        if code == 109 {
            return Err(raise_broken_pipe(instance));
        }
        if code != 997 && code != 10035 {
            return Err(raise_win(instance, code as u32));
        }
    }
    // 目标 buffer 由本 Overlapped 持有到 getresult/Close；新增一份引用。
    unsafe { instance.incref_object(target.as_ptr()) };
    memory.buffer = buffer;
    memory.handle = resolve_socket(handle);
    memory.kind = 5;
    set_bool_attr(instance, this, "pending", true);
    memory.target = Some(target);
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_wsa_send(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "Overlapped.WSASend", kwargs)?;
    let (this, rest) = split_self(instance, bound, args)?;
    let handle = int_arg(instance, "Overlapped.WSASend", rest, 0)?;
    let data = arg(instance, "Overlapped.WSASend", rest, 1)?;
    let flags = optional_int(instance, "Overlapped.WSASend", rest, 2, 0)? as u32;
    let bytes = instance.bytes_like_value(data).ok_or_else(|| {
        instance.raise_builtin_error("TypeError", "WSASend 需要 bytes-like 对象")
    })?;
    let memory = overlapped_ptr(instance, this)?;
    // SAFETY: 同上。
    let memory = unsafe { &mut *memory };
    let wsa = WsaBuf { len: bytes.len() as u32, buf: bytes.as_ptr() as *mut u8 };
    let mut transferred = 0u32;
    let ok = unsafe {
        winsock::WSASend(
            resolve_socket(handle),
            &wsa,
            1,
            &mut transferred,
            flags,
            &mut memory.raw,
            core::ptr::null_mut(),
        )
    };
    if ok != 0 {
        let code = unsafe { winsock::WSAGetLastError() };
        if code != 997 && code != 10035 {
            return Err(raise_win(instance, code as u32));
        }
    }
    memory.buffer = bytes;
    memory.handle = resolve_socket(handle);
    memory.kind = 4;
    set_bool_attr(instance, this, "pending", true);
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_get_result_common(
    instance: &Instance,
    this: NonNull<Header>,
    wait: i32,
    bytes_for_read: bool,
) -> Result<NonNull<Header>, ExecError> {
    let memory = overlapped_ptr(instance, this)?;
    // SAFETY: 同上。
    let memory = unsafe { &mut *memory };
    let mut transferred = 0u32;
    let completed = memory.completed.take();
    if let Some(bytes) = completed {
        transferred = bytes;
    } else {
        // CPython `_overlapped.getresult` 对所有类型（含 socket）都用 `GetOverlappedResult`；
        // 它给出的错误码正是 `asyncio.finish_socket_func` 期待的 Win32 码（64／995 等）。
        let ok = unsafe {
            sys::GetOverlappedResult(memory.handle, &mut memory.raw, &mut transferred, wait)
        };
        if ok == 0 {
            let code = last_error();
            // CPython 口径：只有 **读**（TYPE_READ/TYPE_READINTO，kind 1/3/5）把
            // ERROR_BROKEN_PIPE 当"读到 0 字节"（EOF）；写等其他操作如实抛 BrokenPipeError。
            let is_read = matches!(memory.kind, 1 | 3 | 5);
            if code == 109 && is_read {
                transferred = 0;
            } else if code == 109 {
                return Err(raise_broken_pipe(instance));
            } else {
                return Err(raise_win(instance, code));
            }
        }
    }
    set_bool_attr(instance, this, "pending", false);
    if bytes_for_read && (memory.kind == 1 || memory.kind == 3) {
        let end = (transferred as usize).min(memory.buffer.len());
        Ok(instance.new_bytes(&memory.buffer[..end]))
    } else if memory.kind == 6 || memory.kind == 7 {
        Ok(instance.new_int(i64::from(transferred)))
    } else if memory.kind == 5 {
        let end = (transferred as usize).min(memory.buffer.len());
        if let Some(target) = memory.target.take() {
            // 把内核读到的字节写进目标 bytearray，再归还本对象持有的引用。
            let _ = instance.write_bytearray_at(target, 0, &memory.buffer[..end]);
            // 引用由本对象持有（上面 take 出来）。
            instance.release(target);
        }
        Ok(instance.new_int(i64::from(transferred)))
    } else {
        Ok(instance.new_int(i64::from(transferred)))
    }
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_connect_named_pipe(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "Overlapped.ConnectNamedPipe", kwargs)?;
    let (this, rest) = split_self(instance, bound, args)?;
    let pipe = int_arg(instance, "Overlapped.ConnectNamedPipe", rest, 0)? as HandleRaw;
    let memory = overlapped_ptr(instance, this)?;
    // SAFETY: memory 来自 Box，存活到 Close。
    let memory = unsafe { &mut *memory };
    let ok = unsafe { sys::ConnectNamedPipe(pipe, &mut memory.raw) };
    if ok == 0 {
        let code = last_error();
        if code == 535 {
            // ERROR_PIPE_CONNECTED：客户端已在等待，连接立即完成，不需要等完成包。
            // 但 windows_utils 仍会 `ov.GetOverlappedResult(True)` ⇒ 把事件置位，
            // 否则它会永远等一个不会到来的完成包。
            unsafe { sys::SetEvent(memory.raw.event) };
            memory.handle = pipe;
            memory.kind = 0;
            return Ok(instance.new_int(1));
        }
        if code != 997 {
            return Err(raise_win(instance, code));
        }
    }
    memory.handle = pipe;
    memory.kind = 0;
    Ok(instance.new_int(0))
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_getresult(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "Overlapped.getresult", kwargs)?;
    let (this, _rest) = split_self(instance, bound, args)?;
    overlapped_get_result_common(instance, this, 1, true)
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_get_overlapped_result(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "Overlapped.GetOverlappedResult", kwargs)?;
    let (this, rest) = split_self(instance, bound, args)?;
    let wait = optional_int(instance, "Overlapped.GetOverlappedResult", rest, 0, 1)? as i32;
    overlapped_get_result_common(instance, this, wait, false)
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_cancel(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "Overlapped.cancel", kwargs)?;
    let (this, _rest) = split_self(instance, bound, args)?;
    let memory = overlapped_ptr(instance, this)?;
    // SAFETY: memory 来自 Box，存活到 Close；handle 为 0 时没有在途操作。
    let memory = unsafe { &mut *memory };
    if memory.handle != 0 {
        let ok = unsafe { sys::CancelIoEx(memory.handle, &mut memory.raw) };
        if ok == 0 {
            let code = last_error();
            // ERROR_NOT_FOUND=1168：没有待取消的 I/O，按幂等处理。
            if code != 1168 && code != 995 {
                return Err(raise_win(instance, code));
            }
        }
        memory.handle = 0;
    }
    set_bool_attr(instance, this, "pending", false);
    Ok(instance.new_none())
}

/// 数据面未接线的方法：**如实** `NotImplementedError`（不假装成功）。
#[allow(unsafe_code)]
pub(crate) fn overlapped_unwired(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Err(instance.raise_builtin_error(
        "NotImplementedError",
        "重叠 I/O 数据面尚未接线（§12.24 剩余：ReadFile／WriteFile／WSARecv／WSASend）",
    ))
}

pub(crate) fn make_native(instance: &Instance, name: &str, function: pyawa_core::NativeFn) -> NonNull<Header> {
    let ty = instance
        .type_named("builtin_function_or_method")
        .expect("builtin_function_or_method 在引导期已登记");
    let object = instance.alloc(BuiltinFunctionObject::new(
        ty,
        Box::leak(name.to_owned().into_boxed_str()),
        core::cell::Cell::new(function),
    ));
    object.into_raw().cast::<Header>()
}

pub(crate) fn module_namespace(instance: &Instance, name: &str) -> Option<NonNull<Header>> {
    let modules = instance.modules()?;
    let module = instance.dict_get(modules, name)?;
    pyawa_core::mounted_instance_dict(instance, module)
}

/// Windows Proactor 的 `_signal.set_wakeup_fd` 兼容：selft-pipe fd 是 provider 句柄，
/// `_signal` 的记账层无法校验“宿主 fd 有效且非阻塞”；这里只接受并返回前值占位（-1），
/// 让 Proactor 的自唤醒设置不被记账层挡住。selector 模式不走这条。
#[allow(unsafe_code)]
pub(crate) fn signal_set_wakeup_fd(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "_signal.set_wakeup_fd", kwargs)?;
    let fd = int_arg(instance, "_signal.set_wakeup_fd", args, 0)?;
    if fd < -1 {
        return Err(instance.raise_builtin_error("ValueError", "invalid fd"));
    }
    Ok(instance.new_int(-1))
}

#[allow(unsafe_code)]
pub(crate) fn winapi_connect_named_pipe(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let handle = int_arg(instance, "_winapi.ConnectNamedPipe", args, 0)?;
    let Some(namespace) = module_namespace(instance, "_overlapped") else {
        return Err(instance.raise_builtin_error("RuntimeError", "_overlapped 不可用"));
    };
    let Some(class) = instance.dict_get(namespace, "Overlapped") else {
        return Err(instance.raise_builtin_error("RuntimeError", "_overlapped.Overlapped 不可用"));
    };
    // 用类型调用走正常的构造/分配路径（不能手工猜 instance_size）。
    let object = pyawa_core::call_value(instance, class, &[], &[])?;
    let handle_object = instance.new_int(handle);
    let result = overlapped_connect_named_pipe(instance, Some(object), &[handle_object], &[])?;
    instance.release(result);
    Ok(object)
}

/// `_overlapped.ConnectPipe(address)`：打开**命名管道客户端端**（CPython `do_ConnectPipe` 同参数：
/// `CreateFileW(..., GENERIC_READ|GENERIC_WRITE, OPEN_EXISTING, FILE_FLAG_OVERLAPPED)`），返回裸
/// Win32 HANDLE；`Lib/asyncio/windows_events.py:644` 的 `create_pipe_connection()` 用它，再由
/// `windows_utils.PipeHandle` 包成可读写的管道对象（读／写走已有的重叠 `ReadFile`／`WriteFile`）。
///
/// 失败必须带 `winerror`：`windows_events.py:650` 靠 `exc.winerror == _overlapped.ERROR_PIPE_BUSY`
/// 退避重试；`ERROR_PIPE_BUSY` 等值来自 stdlib 桩里已登记的真实常量。
#[allow(unsafe_code)]
pub(crate) fn overlapped_connect_pipe(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "_overlapped.ConnectPipe", kwargs)?;
    let address = optional_text(instance, "_overlapped.ConnectPipe", args, 0)?
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "ConnectPipe 需要管道地址"))?;
    let wide = wide_opt(Some(&address)).expect("地址非 None");
    // SAFETY: wide 是 NUL 结尾 UTF-16；参数与 CPython `do_ConnectPipe` 一致。
    let handle = unsafe {
        sys::CreateFileW(
            wide.as_ptr(),
            0x8000_0000 | 0x4000_0000, // GENERIC_READ|GENERIC_WRITE
            0,                          // 不共享
            core::ptr::null_mut(),      // 默认安全属性
            3,                          // OPEN_EXISTING
            0x4000_0000,                // FILE_FLAG_OVERLAPPED
            0,                          // 无模板
        )
    };
    if handle == -1isize {
        return Err(raise_win_typed(instance, "OSError", last_error()));
    }
    // CPython 口径：不是管道 ⇒ 关句柄并抛 OSError("Not a pipe")（`FILE_TYPE_PIPE` ＝ 3）。
    if unsafe { sys::GetFileType(handle) } != 3 {
        unsafe { sys::CloseHandle(handle) };
        return Err(instance.raise_builtin_error("OSError", "Not a pipe"));
    }
    Ok(instance.new_int(handle as i64))
}

