// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **安装真实面**（只由便利装配路径调用；裸 ABI 宿主仍拿到 stdlib 的诚实桩）。
pub fn install(instance: &Instance) {
    if let Some(namespace) = module_namespace(instance, "_winapi") {
        for (name, handler) in [
            ("CreateFile", create_file as pyawa_core::NativeFn),
            ("CreatePipe", create_pipe as pyawa_core::NativeFn),
            ("GetStdHandle", get_std_handle as pyawa_core::NativeFn),
            ("GetCurrentProcess", get_current_process as pyawa_core::NativeFn),
            ("DuplicateHandle", duplicate_handle as pyawa_core::NativeFn),
            ("GetFileType", get_file_type as pyawa_core::NativeFn),
            ("GetExitCodeProcess", get_exit_code_process as pyawa_core::NativeFn),
            ("TerminateProcess", terminate_process as pyawa_core::NativeFn),
            ("CreateProcess", create_process as pyawa_core::NativeFn),
            ("ReadFile", sync_read_file as pyawa_core::NativeFn),
            ("WriteFile", sync_write_file as pyawa_core::NativeFn),
            ("CreateNamedPipe", create_named_pipe as pyawa_core::NativeFn),
            ("ConnectNamedPipe", winapi_connect_named_pipe as pyawa_core::NativeFn),
            ("CreateEvent", create_event as pyawa_core::NativeFn),
            ("SetEvent", set_event as pyawa_core::NativeFn),
            ("ResetEvent", reset_event as pyawa_core::NativeFn),
            ("CloseHandle", close_handle as pyawa_core::NativeFn),
            ("WaitForSingleObject", wait_for_single_object as pyawa_core::NativeFn),
            ("CreateIoCompletionPort", create_io_completion_port as pyawa_core::NativeFn),
            ("PostQueuedCompletionStatus", post_queued_completion_status as pyawa_core::NativeFn),
            ("GetQueuedCompletionStatus", get_queued_completion_status as pyawa_core::NativeFn),
            ("GetLastError", get_last_error as pyawa_core::NativeFn),
            ("GetCurrentProcessId", current_process_id as pyawa_core::NativeFn),
            ("GetCurrentThreadId", current_thread_id as pyawa_core::NativeFn),
        ] {
            let function = make_native(instance, name, handler);
            instance.dict_set(namespace, name, function);
        }
        // `_winapi.INFINITE` 必须是 Win32 的 0xFFFFFFFF（stdlib 占位桩给了 -1；
        // Proactor 的 `math.ceil(timeout*1e3) >= INFINITE` 会因此误报 timeout too big）。
        let infinite = instance.new_int(i64::from(u32::MAX));
        instance.dict_set(namespace, "INFINITE", infinite);
    }
    if let Some(namespace) = module_namespace(instance, "_overlapped") {
        for (name, handler) in [
            // **模块级 `BindLocal`**：`asyncio.windows_events.connect()` 在 `ConnectEx` 之前
            // 直接调它（CPython 的 `_overlapped.BindLocal(sock, family)`；不是 `Overlapped` 方法）。
            ("BindLocal", overlapped_bind_local as pyawa_core::NativeFn),
            ("CreateIoCompletionPort", overlapped_module_create_iocp as pyawa_core::NativeFn),
            ("GetQueuedCompletionStatus", overlapped_module_get_queued as pyawa_core::NativeFn),
            ("RegisterWaitWithQueue", register_wait_with_queue as pyawa_core::NativeFn),
            ("CreateEvent", overlapped_create_event as pyawa_core::NativeFn),
            ("UnregisterWaitEx", unregister_wait_ex as pyawa_core::NativeFn),
            ("UnregisterWait", unregister_wait_ex as pyawa_core::NativeFn),
            ("ConnectPipe", overlapped_connect_pipe as pyawa_core::NativeFn),
        ] {
            let function = make_native(instance, name, handler);
            instance.dict_set(namespace, name, function);
        }
        if let Some(class) = build_overlapped_class(instance) {
            instance.dict_set(namespace, "Overlapped", class);
        }
    }
    // **Windows 口径：`OSError.winerror` 属性恒存在**（CPython 里非 Win32 错误读作 `None`）。
    // 平台层抛错用实例属性覆盖（`raise_win_typed`）；`_socket`／`net` 等其它层抛的 `OSError`
    // 读到类属性 `None` ⇒ `Lib/asyncio/windows_events.py` 的 `exc.winerror` 分支不会 AttributeError。
    if let Some(os_error) = instance.type_named("OSError") {
        let none = instance.new_none();
        if let Some(old) = instance.set_type_attribute(os_error, "winerror", none) {
            instance.release(old);
        }
    }
}

#[allow(unsafe_code)]
pub(crate) fn cli_os_close(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "os.close", kwargs)?;
    let fd = int_arg(instance, "os.close", args, 0)?;
    let handle = osf_table()
        .as_mut()
        .and_then(|map| map.remove(&(fd as i32)));
    if let Some(handle) = handle {
        // SAFETY: 句柄由 msvcrt.open_osfhandle 收下。
        unsafe { sys::CloseHandle(handle) };
        return Ok(instance.new_none());
    }
    // 普通 fs fd 仍走能力域。
    let _ = instance.fs_close(fd.max(0) as u64);
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn socket_inet_pton(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "_socket.inet_pton", kwargs)?;
    let guest_family = int_arg(instance, "_socket.inet_pton", args, 0)? as i32;
    // guest 族号是 canonical（`CP-47`）：2 ⇒ 4B、10 ⇒ 16B；进 Winsock 前映射 10 ⇒ 23。
    let (win_family, length) = match guest_family {
        family::AF_INET => (family::AF_INET, 4usize),
        family::AF_INET6 => (i32::from(WSA_AF_INET6), 16usize),
        // 其它族按真实机器语义回 `EAFNOSUPPORT`（CPython 同一口径）。
        _ => return Err(raise_win(instance, 10047)),
    };
    let text = optional_text(instance, "_socket.inet_pton", args, 1)?
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "inet_pton 需要地址串"))?;
    let mut buffer = [0u8; 16];
    let c_text = std::ffi::CString::new(text).map_err(|_| {
        instance.raise_builtin_error("ValueError", "地址串含 NUL")
    })?;
    // SAFETY: buffer 16 字节（≥ 该族要求的 4／16）；CString NUL 结尾。
    let rc = unsafe { winsock::inet_pton(win_family, c_text.as_ptr().cast::<u8>(), buffer.as_mut_ptr()) };
    if rc != 1 {
        return Err(instance.raise_builtin_error("OSError", "inet_pton 失败"));
    }
    Ok(instance.new_bytes(&buffer[..length]))
}

#[allow(unsafe_code)]
pub(crate) fn socket_inet_ntop(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "_socket.inet_ntop", kwargs)?;
    let guest_family = int_arg(instance, "_socket.inet_ntop", args, 0)? as i32;
    let packed = arg(instance, "_socket.inet_ntop", args, 1)?;
    let bytes = instance.bytes_like_value(packed).ok_or_else(|| {
        instance.raise_builtin_error("TypeError", "inet_ntop 需要 bytes-like")
    })?;
    // 族与 packed 长度**必须先校验**：Winsock 的 `inet_ntop` 不接源长度，族和长度不符会越界读。
    let (win_family, expected) = match guest_family {
        family::AF_INET => (family::AF_INET, 4usize),
        family::AF_INET6 => (i32::from(WSA_AF_INET6), 16usize),
        other => {
            return Err(instance.raise_builtin_error(
                "ValueError",
                &format!("unknown address family {other}"),
            ))
        }
    };
    if bytes.len() != expected {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "invalid length of packed IP address string",
        ));
    }
    let mut output = [0u8; 64];
    // SAFETY: bytes 指针在调用期间有效；output 足够大。
    let rc = unsafe {
        winsock::inet_ntop(win_family, bytes.as_ptr(), output.as_mut_ptr(), output.len())
    };
    if rc.is_null() {
        return Err(instance.raise_builtin_error("OSError", "inet_ntop 失败"));
    }
    let text = unsafe { std::ffi::CStr::from_ptr(rc.cast()) }.to_string_lossy();
    Ok(instance.new_str(&text))
}

/// **CLI 专用**的 msvcrt 句柄转换面（`asyncio.windows_utils.Popen` 需要把管道 HANDLE 变 CRT fd）。
pub fn install_cli_msvcrt_compat(instance: &Instance) {
    if let Some(namespace) = module_namespace(instance, "msvcrt") {
        for (name, handler) in [
            ("open_osfhandle", msvcrt_open_osfhandle as pyawa_core::NativeFn),
            ("get_osfhandle", msvcrt_get_osfhandle as pyawa_core::NativeFn),
            ("_close", msvcrt_close as pyawa_core::NativeFn),
        ] {
            let function = make_native(instance, name, handler);
            instance.dict_set(namespace, name, function);
        }
    }
    if let Some(namespace) = module_namespace(instance, "os") {
        let function = make_native(instance, "close", cli_os_close as pyawa_core::NativeFn);
        instance.dict_set(namespace, "close", function);
    }
    if let Some(namespace) = module_namespace(instance, "_socket") {
        for (name, handler) in [
            ("inet_pton", socket_inet_pton as pyawa_core::NativeFn),
            ("inet_ntop", socket_inet_ntop as pyawa_core::NativeFn),
        ] {
            let function = make_native(instance, name, handler);
            instance.dict_set(namespace, name, function);
        }
    }
}

/// **Proactor 专用**的 `_signal.set_wakeup_fd` 兼容安装（仅 CLI 便利路径调用）。
/// 不放进通用 `install`：裸 `paL_newstate` 的 `_signal` 记账语义测试仍保持诚实桩。
pub fn install_proactor_signal_compat(instance: &Instance) {
    if let Some(namespace) = module_namespace(instance, "_signal") {
        let function = make_native(instance, "set_wakeup_fd", signal_set_wakeup_fd as pyawa_core::NativeFn);
        instance.dict_set(namespace, "set_wakeup_fd", function);
    }
}

pub(crate) fn build_overlapped_class(instance: &Instance) -> Option<NonNull<Header>> {
    let base = instance
        .type_named("object")
        .expect("object 在引导期已登记")
        .cast::<Header>();
    let class_namespace = instance.new_dict();
    for (name, handler) in [
        ("__init__", overlapped_init as pyawa_core::NativeFn),
        ("Close", overlapped_close as pyawa_core::NativeFn),
        ("cancel", overlapped_cancel as pyawa_core::NativeFn),
        // `GetOverlappedResult` 也属于"数据面"（没有真实投递过的 OVERLAPPED ⇒ 如实未接线，
        // 不用事件句柄硬调出假语义）。
        ("GetOverlappedResult", overlapped_get_overlapped_result as pyawa_core::NativeFn),
        ("getresult", overlapped_getresult as pyawa_core::NativeFn),
        ("ReadFile", overlapped_read_file as pyawa_core::NativeFn),
        ("WriteFile", overlapped_write_file as pyawa_core::NativeFn),
        ("ReadFileInto", overlapped_read_file_into as pyawa_core::NativeFn),
        ("WSARecv", overlapped_wsa_recv as pyawa_core::NativeFn),
        ("WSARecvInto", overlapped_wsa_recv_into as pyawa_core::NativeFn),
        ("AcceptEx", overlapped_accept_ex as pyawa_core::NativeFn),
        ("ConnectEx", overlapped_connect_ex as pyawa_core::NativeFn),
        ("WSASend", overlapped_wsa_send as pyawa_core::NativeFn),
        ("ConnectNamedPipe", overlapped_connect_named_pipe as pyawa_core::NativeFn),
        ("DisconnectNamedPipe", overlapped_unwired as pyawa_core::NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.dict_set(class_namespace, name, function);
    }
    pyawa_core::build_class_from_parts(
        instance,
        "Overlapped".to_owned(),
        vec![base],
        class_namespace,
        None,
    )
    .ok()
}
