// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub(crate) type HandleRaw = isize;

#[repr(C)]
#[derive(Default)]
pub(crate) struct OverlappedInner {
    pub(crate) internal: usize,
    pub(crate) internal_high: usize,
    pub(crate) offset: u32,
    pub(crate) offset_high: u32,
    pub(crate) event: HandleRaw,
}

#[repr(C)]
pub(crate) struct OverlappedMemory {
    pub(crate) raw: OverlappedInner,
    /// 重叠 I/O 的缓冲区（必须活到完成包归还）。
    pub(crate) buffer: Vec<u8>,
    /// 发起 I/O 的原始 Win32 句柄（`GetOverlappedResult` 用）。
    pub(crate) handle: HandleRaw,
    /// 操作种类：0=无、1=读、2=写、3=socket recv、4=socket send、5=recv_into、
    /// 6=AcceptEx、7=ConnectEx。
    pub(crate) kind: u8,
    /// `WSARecvInto` 的目标 bytearray（持有引用；`getresult` 写入后释放）。
    pub(crate) target: Option<NonNull<Header>>,
    /// 操作已同步完成时记录字节数（避免等一个不会到来的 IOCP 完成包）。
    pub(crate) completed: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HandleKind {
    /// 事件（`CreateEvent`）。
    Event,
    /// 完成端口（`CreateIoCompletionPort`）。
    Iocp,
}

pub(crate) struct HandleEntry {
    pub(crate) raw: HandleRaw,
    pub(crate) kind: HandleKind,
}

pub(crate) static HANDLES: Mutex<Option<HashMap<u64, HandleEntry>>> = Mutex::new(None);
/// **CRT fd 的旁表**：`msvcrt.open_osfhandle` 返回高位合成 fd，避免 `os.close(fd)` 把
/// 能力表里同号段的 socket/pipe 句柄误关（Proactor 自管道曾被误关）。
pub(crate) static NEXT_OSF_FD: AtomicU64 = AtomicU64::new(0x4000_0000);
pub(crate) static OSF_HANDLES: Mutex<Option<HashMap<i32, HandleRaw>>> = Mutex::new(None);

pub(crate) fn osf_table() -> std::sync::MutexGuard<'static, Option<HashMap<i32, HandleRaw>>> {
    OSF_HANDLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

pub(crate) fn table() -> std::sync::MutexGuard<'static, Option<HashMap<u64, HandleEntry>>> {
    HANDLES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn store(raw: HandleRaw, kind: HandleKind) -> i64 {
    let id = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    table()
        .get_or_insert_with(HashMap::new)
        .insert(id, HandleEntry { raw, kind });
    id as i64
}

pub(crate) fn entry_of(instance: &Instance, value: i64) -> Result<(u64, HandleRaw, HandleKind), ExecError> {
    let id = u64::try_from(value).ok();
    let found = id.and_then(|id| table().as_ref().and_then(|map| map.get(&id).map(|entry| (entry.raw, entry.kind))));
    match (id, found) {
        (Some(id), Some((raw, kind))) => Ok((id, raw, kind)),
        _ => Err(instance.raise_builtin_error("OSError", "[WinError 6] 无效的 Win32 句柄")),
    }
}

pub(crate) fn raw_handle(instance: &Instance, value: i64) -> Result<HandleRaw, ExecError> {
    if let Ok((_, raw, _)) = entry_of(instance, value) {
        return Ok(raw);
    }
    if value > 0 {
        return Ok(value as HandleRaw);
    }
    Err(instance.raise_builtin_error("OSError", "[WinError 6] 无效的 Win32 句柄"))
}

pub(crate) fn release_handle(instance: &Instance, value: i64) -> Result<HandleRaw, ExecError> {
    if let Ok((id, raw, _)) = entry_of(instance, value) {
        if table().as_mut().and_then(|map| map.remove(&id)).is_some() {
            return Ok(raw);
        }
    }
    // `CreateFile` 交回的是**裸 Win32 句柄**（CPython `_winapi` 口径），不在旁表里。
    if value > 0 {
        return Ok(value as HandleRaw);
    }
    Err(instance.raise_builtin_error("OSError", "[WinError 6] 无效的 Win32 句柄"))
}

/// 抛 `OSError` 一族的 Win32／WSA 错误，并带上 **`winerror` 属性**（CPython `_overlapped`／
/// `_winapi` 口径：`PyErr_SetExcFromWindowsErr` 会写这个属性）。
///
/// `Lib/asyncio/windows_events.py` 的 `IocpProactor.finish_socket_func` 会对 `OSError`
/// 直接读 `exc.winerror`（判断 `ERROR_NETNAME_DELETED`／`ERROR_OPERATION_ABORTED`）⇒ 没有
/// 该属性时"连接被重置"会退化成 `AttributeError`，在事件循环回调里炸掉。
///
/// 构造走「正常类型调用 + 设属性」，失败时退回不带属性的诚实文本（不静默丢错误）。
pub(crate) fn raise_win_typed(instance: &Instance, class_name: &str, code: u32) -> ExecError {
    let message = format!("[WinError {code}] Win32 调用失败");
    let Some(exception_type) = instance.type_named(class_name) else {
        return instance.raise_builtin_error(class_name, &message);
    };
    let text = instance.new_str(&message);
    let built = pyawa_core::call_value(instance, exception_type.cast::<Header>(), &[text], &[]);
    instance.release(text);
    let Ok(exception) = built else {
        return instance.raise_builtin_error(class_name, &message);
    };
    // `set_attribute_value` 自己会为属性表持一份引用；这里只处置自己这份。
    let winerror = instance.new_int(i64::from(code));
    let attached = instance.set_attribute_value(exception, "winerror", winerror);
    instance.release(winerror);
    if attached.is_err() {
        instance.release(exception);
        return instance.raise_builtin_error(class_name, &message);
    }
    pyawa_core::raise_object_public(instance, exception)
}

pub(crate) fn raise_win(instance: &Instance, code: u32) -> ExecError {
    raise_win_typed(instance, "OSError", code)
}

/// `ERROR_BROKEN_PIPE`（对端已关）的 **同步** 失败：CPython `do_ReadFile`／`do_WSARecv`
/// 在这里抛 `BrokenPipeError`，`asyncio` 的 `IocpProactor.recv()/recv_into()` 用
/// `except BrokenPipeError` 把它当 EOF（`_result(b'')`／`_result(0)`）。
///
/// **不能**伪造成"0 字节完成"：那会往 Proactor 的 `_cache` 里塞一条永远等不到完成包的记录，
/// `IocpProactor.close()` 的 `while self._cache: self._poll(...)` 会死循环（Windows CI 实测挂死）。
pub(crate) fn raise_broken_pipe(instance: &Instance) -> ExecError {
    raise_win_typed(instance, "BrokenPipeError", 109)
}

#[allow(unsafe_code)]
pub(crate) fn last_error() -> u32 {
    // SAFETY: 无参、线程局部读。
    unsafe { sys::GetLastError() }
}

/// UTF-8 ⇒ NUL 结尾 UTF-16（`None` ⇒ NULL）。
pub(crate) fn wide_opt(text: Option<&str>) -> Option<Vec<u16>> {
    text.map(|text| text.encode_utf16().chain(core::iter::once(0)).collect())
}

// --------------------------------------------------------------------------- //
// Win32 FFI（`kernel32`；本 crate 是平台集中点）
// --------------------------------------------------------------------------- //

#[repr(C)]
pub(crate) struct SecurityAttributes {
    pub(crate) length: u32,
    pub(crate) descriptor: *mut c_void,
    pub(crate) inherit: i32,
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct StartupInfoW {
    pub(crate) cb: u32,
    pub(crate) reserved: *mut u16,
    pub(crate) desktop: *mut u16,
    pub(crate) title: *mut u16,
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) x_size: u32,
    pub(crate) y_size: u32,
    pub(crate) x_count_chars: u32,
    pub(crate) y_count_chars: u32,
    pub(crate) fill_attribute: u32,
    pub(crate) flags: u32,
    pub(crate) show_window: u16,
    pub(crate) reserved2_size: u16,
    pub(crate) reserved2: *mut u8,
    pub(crate) std_input: HandleRaw,
    pub(crate) std_output: HandleRaw,
    pub(crate) std_error: HandleRaw,
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct StartupInfoExW {
    pub(crate) info: StartupInfoW,
    pub(crate) attribute_list: *mut c_void,
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct ProcessInformation {
    pub(crate) process: HandleRaw,
    pub(crate) thread: HandleRaw,
    pub(crate) process_id: u32,
    pub(crate) thread_id: u32,
}

#[repr(C)]
pub(crate) struct WaitContext {
    pub(crate) iocp: HandleRaw,
    pub(crate) overlapped: *mut OverlappedInner,
}

pub(crate) static WAIT_CONTEXTS: Mutex<Option<HashMap<HandleRaw, usize>>> = Mutex::new(None);

#[allow(unsafe_code)]
pub(crate) unsafe extern "system" fn wait_callback(context: *mut c_void, _timed_out: u8) {
    // SAFETY: context 是 register_wait_with_queue 放进去的 WaitContext，注销前一直存活。
    let context = unsafe { &*(context as *const WaitContext) };
    // SAFETY: iocp/overlapped 均来自调用方活对象。
    unsafe {
        sys::PostQueuedCompletionStatus(context.iocp, 0, 0, context.overlapped);
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SockaddrIn {
    pub(crate) family: u16,
    pub(crate) port: u16,
    pub(crate) addr: [u8; 4],
    pub(crate) zero: [u8; 8],
}

/// Winsock `SOCKADDR_IN6`（**28 字节**；`CP-47`：16B 地址 ＋ 2B 端口 ＋ flowinfo/scope）。
///
/// `sin6_family` 必须写 **Winsock 的 23**（guest／canonical 是 10）。
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SockaddrIn6 {
    pub(crate) family: u16,
    pub(crate) port: u16,
    pub(crate) flowinfo: u32,
    pub(crate) addr: [u8; 16],
    pub(crate) scope_id: u32,
}

const _: () = assert!(core::mem::size_of::<SockaddrIn6>() == 28);

/// Winsock 的 `AF_INET6`（**23**；guest／canonical 是 10，见 `CP-47`）。
pub(crate) const WSA_AF_INET6: u16 = 23;

/// `ConnectEx`／`BindLocal` 的地址族映射：guest（canonical，`CP-47`）⇒ Winsock。
///
/// **10 ≠ 23**：IPv6 的 guest 族号是 POSIX 的 10，Winsock 的 `AF_INET6` 是 23。
pub(crate) fn winsock_family_of_guest(af: i32) -> Option<u16> {
    match af {
        family::AF_INET => Some(family::AF_INET as u16),
        family::AF_INET6 => Some(WSA_AF_INET6),
        _ => None,
    }
}

/// `ConnectEx` 的出站地址：按族二选一（`CP-39`／`CP-47`）。
#[derive(Clone, Copy)]
pub(crate) enum ConnectSockaddr {
    V4(SockaddrIn),
    V6(SockaddrIn6),
}

impl ConnectSockaddr {
    pub(crate) fn  as_ptr(&self) -> *const c_void {
        match self {
            ConnectSockaddr::V4(value) => (value as *const SockaddrIn).cast::<c_void>(),
            ConnectSockaddr::V6(value) => (value as *const SockaddrIn6).cast::<c_void>(),
        }
    }

    pub(crate) fn  len(&self) -> i32 {
        match self {
            ConnectSockaddr::V4(_) => core::mem::size_of::<SockaddrIn>() as i32,
            ConnectSockaddr::V6(_) => core::mem::size_of::<SockaddrIn6>() as i32,
        }
    }
}

#[repr(C)]
pub(crate) struct WsaBuf {
    pub(crate) len: u32,
    pub(crate) buf: *mut u8,
}

/// provider 句柄 ⇒ 原生 SOCKET；非 net 句柄按原值当 raw（`_winapi` 直建 socket 的路径）。
pub(crate) fn resolve_socket(handle: i64) -> HandleRaw {
    crate::net_windows::raw_socket_for_handle(handle).map(|socket| socket as HandleRaw).unwrap_or(handle as HandleRaw)
}


// --------------------------------------------------------------------------- //
// 参数工具（与 winreg 同口径：整数/字符串/None；不支持 kwargs）
// --------------------------------------------------------------------------- //

pub(crate) fn no_kwargs(instance: &Instance, name: &str, kwargs: &[(NonNull<Header>, NonNull<Header>)]) -> Result<(), ExecError> {
    if kwargs.is_empty() {
        Ok(())
    } else {
        Err(instance.raise_builtin_error("TypeError", &format!("{name}() 不支持关键字实参")))
    }
}

pub(crate) fn arg(instance: &Instance, name: &str, args: &[NonNull<Header>], index: usize) -> Result<NonNull<Header>, ExecError> {
    args.get(index).copied().ok_or_else(|| {
        instance.raise_builtin_error("TypeError", &format!("{name}() 缺少第 {} 个实参", index + 1))
    })
}

pub(crate) fn int_arg(instance: &Instance, name: &str, args: &[NonNull<Header>], index: usize) -> Result<i64, ExecError> {
    let object = arg(instance, name, args, index)?;
    instance.int_value(object).ok_or_else(|| {
        instance.raise_builtin_error("TypeError", &format!("{name}() 的第 {} 个实参应为整数", index + 1))
    })
}

pub(crate) fn optional_int(instance: &Instance, name: &str, args: &[NonNull<Header>], index: usize, fallback: i64) -> Result<i64, ExecError> {
    match args.get(index) {
        Some(object) => instance.int_value(*object).ok_or_else(|| {
            instance.raise_builtin_error("TypeError", &format!("{name}() 的第 {} 个实参应为整数", index + 1))
        }),
        None => Ok(fallback),
    }
}

pub(crate) fn optional_text(instance: &Instance, name: &str, args: &[NonNull<Header>], index: usize) -> Result<Option<String>, ExecError> {
    match args.get(index) {
        None => Ok(None),
        Some(object) => {
            if *object == instance.singletons().none() {
                return Ok(None);
            }
            instance
                .text_of(*object)
                .map(|text| Some(text.to_owned()))
                .ok_or_else(|| {
                    instance.raise_builtin_error("TypeError", &format!("{name}() 的第 {} 个实参应为 str 或 None", index + 1))
                })
        }
    }
}

// --------------------------------------------------------------------------- //
// `_winapi` 真实函数
// --------------------------------------------------------------------------- //

#[allow(unsafe_code)]
pub(crate) fn create_event(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "CreateEvent", kwargs)?;
    let _security = arg(instance, "CreateEvent", args, 0)?; // 首批只接受 None（安全描述符未接）
    let manual = optional_int(instance, "CreateEvent", args, 1, 0)?;
    let initial = optional_int(instance, "CreateEvent", args, 2, 0)?;
    let name = optional_text(instance, "CreateEvent", args, 3)?;
    let name_wide = wide_opt(name.as_deref());
    let name_ptr = name_wide.as_ref().map_or(core::ptr::null(), |text| text.as_ptr());
    // SAFETY: name_ptr 要么 NULL、要么 NUL 结尾 UTF-16（上面刚构造）。
    let handle = unsafe { sys::CreateEventW(core::ptr::null_mut(), manual as i32, initial as i32, name_ptr) };
    if handle == 0 {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_int(store(handle, HandleKind::Event)))
}

#[allow(unsafe_code)]
pub(crate) fn create_file(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "CreateFile", kwargs)?;
    let path = optional_text(instance, "CreateFile", args, 0)?
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "CreateFile 需要路径"))?;
    // 常用默认：GENERIC_READ|GENERIC_WRITE；其余参数按 CPython 调用点给。
    let access = optional_int(instance, "CreateFile", args, 1, 0x8000_0000 | 0x4000_0000)? as u32;
    let share = optional_int(instance, "CreateFile", args, 2, 0)? as u32;
    let _security = args.get(3).copied();
    let disposition = optional_int(instance, "CreateFile", args, 4, 3)? as u32; // OPEN_EXISTING
    let flags = optional_int(instance, "CreateFile", args, 5, 0)? as u32;
    let wide = wide_opt(Some(&path)).expect("路径非 None");
    // `subprocess` 的 stdio 句柄要能被 child 继承（windows_utils.pipe 的客户端端）。
    let mut security = SecurityAttributes {
        length: core::mem::size_of::<SecurityAttributes>() as u32,
        descriptor: core::ptr::null_mut(),
        inherit: 1,
    };
    // SAFETY: wide 是 NUL 结尾 UTF-16；security 是活局部量且 bInheritHandle=TRUE。
    let handle = unsafe {
        sys::CreateFileW(
            wide.as_ptr(),
            access,
            share,
            (&mut security as *mut SecurityAttributes).cast::<c_void>(),
            disposition,
            flags,
            0,
        )
    };
    if handle == -1isize {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_int(handle as i64))
}

#[allow(unsafe_code)]
pub(crate) fn create_named_pipe(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "CreateNamedPipe", kwargs)?;
    let name = optional_text(instance, "CreateNamedPipe", args, 0)?
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "CreateNamedPipe 需要名字"))?;
    let open_mode = optional_int(instance, "CreateNamedPipe", args, 1, 3)? as u32; // PIPE_ACCESS_DUPLEX
    let pipe_mode = optional_int(instance, "CreateNamedPipe", args, 2, 0)? as u32;
    let max_instances = optional_int(instance, "CreateNamedPipe", args, 3, 1)? as u32;
    let out_size = optional_int(instance, "CreateNamedPipe", args, 4, 4096)? as u32;
    let in_size = optional_int(instance, "CreateNamedPipe", args, 5, 4096)? as u32;
    let timeout = optional_int(instance, "CreateNamedPipe", args, 6, 0)? as u32;
    let wide = wide_opt(Some(&name)).expect("名字非 None");
    // subprocess 的 pipe 句柄要能被 child 继承。
    let mut security = SecurityAttributes {
        length: core::mem::size_of::<SecurityAttributes>() as u32,
        descriptor: core::ptr::null_mut(),
        inherit: 1,
    };
    // SAFETY: wide 是 NUL 结尾 UTF-16；security 是活局部量且 bInheritHandle=TRUE。
    let handle = unsafe {
        sys::CreateNamedPipeW(
            wide.as_ptr(),
            open_mode,
            pipe_mode,
            max_instances,
            out_size,
            in_size,
            timeout,
            (&mut security as *mut SecurityAttributes).cast::<c_void>(),
        )
    };
    if handle == -1isize {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_int(handle as i64))
}

#[allow(unsafe_code)]
pub(crate) fn create_pipe(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "CreatePipe", kwargs)?;
    let size = optional_int(instance, "CreatePipe", args, 1, 0)?;
    if size < 0 || size > u32::MAX as i64 {
        return Err(instance.raise_builtin_error("OverflowError", "CreatePipe 的 size 越界"));
    }
    let mut read: HandleRaw = 0;
    let mut write: HandleRaw = 0;
    // 子进程要继承管道句柄（subprocess 的 stdio 链）。
    let mut security = SecurityAttributes {
        length: core::mem::size_of::<SecurityAttributes>() as u32,
        descriptor: core::ptr::null_mut(),
        inherit: 1,
    };
    // SAFETY: 出参都是活局部量；security 是活局部量且 bInheritHandle=TRUE。
    let ok = unsafe {
        sys::CreatePipe(
            &mut read,
            &mut write,
            (&mut security as *mut SecurityAttributes).cast::<c_void>(),
            size as u32,
        )
    };
    if ok == 0 {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_tuple(vec![
        instance.new_int(read as i64),
        instance.new_int(write as i64),
    ]))
}

#[allow(unsafe_code)]
pub(crate) fn sync_read_file(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "_winapi.ReadFile", kwargs)?;
    let handle = int_arg(instance, "_winapi.ReadFile", args, 0)? as HandleRaw;
    let size = int_arg(instance, "_winapi.ReadFile", args, 1)?;
    if size < 0 || size > u32::MAX as i64 {
        return Err(instance.raise_builtin_error("OverflowError", "ReadFile 的 size 越界"));
    }
    let mut buffer = vec![0u8; size as usize];
    let mut transferred = 0u32;
    // SAFETY: 同步读；buffer 长度与 size 一致；overlapped=NULL。
    let ok = unsafe {
        sys::ReadFile(
            handle,
            buffer.as_mut_ptr().cast::<c_void>(),
            size as u32,
            &mut transferred,
            core::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(raise_win(instance, last_error()));
    }
    buffer.truncate(transferred as usize);
    Ok(instance.new_bytes(&buffer))
}

#[allow(unsafe_code)]
pub(crate) fn sync_write_file(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "_winapi.WriteFile", kwargs)?;
    let handle = int_arg(instance, "_winapi.WriteFile", args, 0)? as HandleRaw;
    let data = arg(instance, "_winapi.WriteFile", args, 1)?;
    let bytes = instance
        .bytes_like_value(data)
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "WriteFile 需要 bytes-like 对象"))?;
    let mut transferred = 0u32;
    // SAFETY: 同步写；bytes 在调用期间存活；overlapped=NULL。
    let ok = unsafe {
        sys::WriteFile(
            handle,
            bytes.as_ptr().cast::<c_void>(),
            bytes.len() as u32,
            &mut transferred,
            core::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_int(i64::from(transferred)))
}

#[allow(unsafe_code)]
pub(crate) fn get_std_handle(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "GetStdHandle", kwargs)?;
    let which = int_arg(instance, "GetStdHandle", args, 0)? as u32;
    // SAFETY: 无参句柄查询。
    let handle = unsafe { sys::GetStdHandle(which) };
    if handle == 0 || handle == -1isize {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_int(handle as i64))
}

#[allow(unsafe_code)]
pub(crate) fn get_current_process(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "GetCurrentProcess", kwargs)?;
    // SAFETY: 无参。
    Ok(instance.new_int(unsafe { sys::GetCurrentProcess() } as i64))
}

#[allow(unsafe_code)]
pub(crate) fn duplicate_handle(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "DuplicateHandle", kwargs)?;
    // CPython 形状：DuplicateHandle(process, handle, process, desired_access, inherit, options)
    // —— **目标句柄是返回值**，不是入参。
    let source_process = int_arg(instance, "DuplicateHandle", args, 0)? as HandleRaw;
    let source_handle = int_arg(instance, "DuplicateHandle", args, 1)? as HandleRaw;
    let target_process = int_arg(instance, "DuplicateHandle", args, 2)? as HandleRaw;
    let desired_access = optional_int(instance, "DuplicateHandle", args, 3, 0)? as u32;
    let inherit = optional_int(instance, "DuplicateHandle", args, 4, 0)? as i32;
    let options = optional_int(instance, "DuplicateHandle", args, 5, 0)? as u32;
    let mut target: HandleRaw = 0;
    // SAFETY: target 是活局部量。
    let ok = unsafe {
        sys::DuplicateHandle(
            source_process,
            source_handle,
            target_process,
            &mut target,
            desired_access,
            inherit,
            options,
        )
    };
    if ok == 0 {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_int(target as i64))
}

#[allow(unsafe_code)]
pub(crate) fn get_file_type(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "GetFileType", kwargs)?;
    let handle = int_arg(instance, "GetFileType", args, 0)? as HandleRaw;
    // SAFETY: 句柄由宿主给。
    let kind = unsafe { sys::GetFileType(handle) };
    if kind == 0 {
        let code = last_error();
        if code != 0 {
            return Err(raise_win(instance, code));
        }
    }
    Ok(instance.new_int(i64::from(kind)))
}

#[allow(unsafe_code)]
pub(crate) fn get_exit_code_process(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "GetExitCodeProcess", kwargs)?;
    let handle = raw_handle(instance, int_arg(instance, "GetExitCodeProcess", args, 0)?)?;
    let mut code = 0u32;
    // SAFETY: code 是活局部量。
    if unsafe { sys::GetExitCodeProcess(handle, &mut code) } == 0 {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_int(i64::from(code)))
}

#[allow(unsafe_code)]
pub(crate) fn terminate_process(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "TerminateProcess", kwargs)?;
    let handle = raw_handle(instance, int_arg(instance, "TerminateProcess", args, 0)?)?;
    let code = optional_int(instance, "TerminateProcess", args, 1, 1)? as u32;
    // SAFETY: 句柄由宿主给。
    if unsafe { sys::TerminateProcess(handle, code) } == 0 {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_none())
}

