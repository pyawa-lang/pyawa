// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
#[allow(unsafe_code)]
pub(crate) fn create_process(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "CreateProcess", kwargs)?;
    let application = optional_text(instance, "CreateProcess", args, 0)?;
    let command_line = optional_text(instance, "CreateProcess", args, 1)?
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "CreateProcess 需要命令行"))?;
    let mut inherit = optional_int(instance, "CreateProcess", args, 4, 0)? as i32;
    let mut flags = optional_int(instance, "CreateProcess", args, 5, 0)? as u32;
    // 环境块：dict ⇒ 排序后的 `KEY=VALUE\0…\0` UTF-16；None ⇒ NULL（继承）。
    let env = args.get(6).copied();
    let env_block: Option<Vec<u16>> = match env {
        Some(object) if object != instance.singletons().none() => {
            let entries = instance.dict_entries(object).ok_or_else(|| {
                instance.raise_builtin_error("TypeError", "CreateProcess 的 env 必须是 dict")
            })?;
            let mut pairs: Vec<(String, String)> = Vec::with_capacity(entries.len());
            for (key, value) in entries {
                let key = instance.text_of(key).ok_or_else(|| {
                    instance.raise_builtin_error("TypeError", "环境变量名必须是 str")
                })?;
                let value = instance.text_of(value).ok_or_else(|| {
                    instance.raise_builtin_error("TypeError", "环境变量值必须是 str")
                })?;
                pairs.push((key.to_owned(), value.to_owned()));
            }
            pairs.sort_by(|a, b| a.0.to_uppercase().cmp(&b.0.to_uppercase()));
            let mut block = Vec::new();
            for (key, value) in pairs {
                block.extend(key.encode_utf16());
                block.push(b'=' as u16);
                block.extend(value.encode_utf16());
                block.push(0);
            }
            block.push(0);
            Some(block)
        }
        _ => None,
    };
    if env_block.is_some() {
        // CREATE_UNICODE_ENVIRONMENT：UTF-16 环境块必须带这个标志。
        flags |= 0x0000_0400;
    }
    let cwd = optional_text(instance, "CreateProcess", args, 7)?;
    let startup = args.get(8).copied();

    let mut startup_info = StartupInfoW {
        cb: core::mem::size_of::<StartupInfoW>() as u32,
        ..StartupInfoW::default()
    };
    let mut handle_list: Vec<HandleRaw> = Vec::new();
    if let Some(startup) = startup {
        let read = |name: &str| -> i64 {
            instance
                .attribute_optional_of(startup, name)
                .ok()
                .flatten()
                .and_then(|object| instance.int_value(object))
                .unwrap_or(0)
        };
        startup_info.flags = read("dwFlags") as u32;
        startup_info.show_window = read("wShowWindow") as u16;
        startup_info.std_input = read("hStdInput") as HandleRaw;
        startup_info.std_output = read("hStdOutput") as HandleRaw;
        startup_info.std_error = read("hStdError") as HandleRaw;
        if let Ok(Some(attributes)) = instance.attribute_optional_of(startup, "lpAttributeList") {
            if let Some(entries) = instance.dict_entries(attributes) {
                for (key, value) in entries {
                    if instance.text_of(key) == Some("handle_list") {
                        if let Some(items) = instance.list_items(value) {
                            for item in items {
                                if let Some(raw) = instance.int_value(item) {
                                    if raw > 0 {
                                        handle_list.push(raw as HandleRaw);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let mut attribute_storage: Vec<u8> = Vec::new();
    let mut startup_ex = StartupInfoExW::default();
    if !handle_list.is_empty() {
        // Windows 的 PROC_THREAD_ATTRIBUTE_HANDLE_LIST 仍要求 bInheritHandles=TRUE。
        inherit = 1;
    }
    let startup_pointer: *const StartupInfoW;
    if handle_list.is_empty() {
        startup_pointer = &startup_info;
    } else {
        let mut size = 0usize;
        // SAFETY: 第一次调用只取所需字节数。
        unsafe { sys::InitializeProcThreadAttributeList(core::ptr::null_mut(), 1, 0, &mut size) };
        attribute_storage.resize(size, 0);
        // SAFETY: storage 长度 >= size；list 指针有效。
        let ok = unsafe {
            sys::InitializeProcThreadAttributeList(
                attribute_storage.as_mut_ptr().cast::<c_void>(),
                1,
                0,
                &mut size,
            )
        };
        if ok == 0 {
            return Err(raise_win(instance, last_error()));
        }
        // SAFETY: 句柄数组在调用期间存活；attribute 0x00020002 = HANDLE_LIST。
        let update = unsafe {
            sys::UpdateProcThreadAttribute(
                attribute_storage.as_mut_ptr().cast::<c_void>(),
                0,
                0x0002_0002,
                handle_list.as_mut_ptr().cast::<c_void>(),
                handle_list.len() * core::mem::size_of::<HandleRaw>(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            )
        };
        if update == 0 {
            return Err(raise_win(instance, last_error()));
        }
        startup_ex.info = startup_info;
        startup_ex.info.cb = core::mem::size_of::<StartupInfoExW>() as u32;
        startup_ex.attribute_list = attribute_storage.as_mut_ptr().cast::<c_void>();
        flags |= 0x0008_0000; // EXTENDED_STARTUPINFO_PRESENT
        startup_pointer = &startup_ex.info;
    }

    let application_wide = application.as_deref().and_then(|text| wide_opt(Some(text)));
    let mut command_wide = wide_opt(Some(&command_line)).expect("命令行非 None");
    let cwd_wide = cwd.as_deref().and_then(|text| wide_opt(Some(text)));
    let mut process_info = ProcessInformation::default();
    // SAFETY: 宽字符串／STARTUPINFO／PROCESS_INFORMATION 都是活局部量。
    let ok = unsafe {
        sys::CreateProcessW(
            application_wide
                .as_ref()
                .map_or(core::ptr::null(), |text| text.as_ptr()),
            command_wide.as_mut_ptr(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            inherit,
            flags,
            env_block
                .as_ref()
                .map_or(core::ptr::null_mut(), |block| block.as_ptr().cast_mut().cast::<c_void>()),
            cwd_wide
                .as_ref()
                .map_or(core::ptr::null(), |text| text.as_ptr()),
            startup_pointer,
            &mut process_info,
        )
    };
    if ok == 0 {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_tuple(vec![
        instance.new_int(process_info.process as i64),
        instance.new_int(process_info.thread as i64),
        instance.new_int(i64::from(process_info.process_id)),
        instance.new_int(i64::from(process_info.thread_id)),
    ]))
}

#[allow(unsafe_code)]
#[allow(unsafe_code)]
pub(crate) fn msvcrt_open_osfhandle(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "msvcrt.open_osfhandle", kwargs)?;
    let handle = int_arg(instance, "msvcrt.open_osfhandle", args, 0)? as HandleRaw;
    if handle == 0 || handle == -1isize {
        return Err(instance.raise_builtin_error("OSError", "open_osfhandle 收到无效句柄"));
    }
    let fd = NEXT_OSF_FD.fetch_add(1, Ordering::Relaxed) as i32;
    osf_table()
        .get_or_insert_with(HashMap::new)
        .insert(fd, handle);
    Ok(instance.new_int(i64::from(fd)))
}

#[allow(unsafe_code)]
pub(crate) fn msvcrt_get_osfhandle(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "msvcrt.get_osfhandle", kwargs)?;
    let fd = int_arg(instance, "msvcrt.get_osfhandle", args, 0)? as i32;
    let handle = osf_table().as_ref().and_then(|map| map.get(&fd).copied());
    match handle {
        Some(handle) => Ok(instance.new_int(handle as i64)),
        None => Err(instance.raise_builtin_error("OSError", "get_osfhandle 收到未知 fd")),
    }
}

#[allow(unsafe_code)]
pub(crate) fn msvcrt_close(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "msvcrt._close", kwargs)?;
    let fd = int_arg(instance, "msvcrt._close", args, 0)? as i32;
    let handle = osf_table().as_mut().and_then(|map| map.remove(&fd));
    if let Some(handle) = handle {
        // SAFETY: 句柄由 open_osfhandle 收下；关闭一次。
        unsafe { sys::CloseHandle(handle) };
    }
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn register_wait_with_queue(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "_overlapped.RegisterWaitWithQueue", kwargs)?;
    let handle = int_arg(instance, "_overlapped.RegisterWaitWithQueue", args, 0)? as HandleRaw;
    let iocp = int_arg(instance, "_overlapped.RegisterWaitWithQueue", args, 1)? as HandleRaw;
    let overlapped = int_arg(instance, "_overlapped.RegisterWaitWithQueue", args, 2)? as usize
        as *mut OverlappedInner;
    let timeout = u32::try_from(optional_int(
        instance,
        "_overlapped.RegisterWaitWithQueue",
        args,
        3,
        u32::MAX as i64,
    )?)
    .map_err(|_| instance.raise_builtin_error("OverflowError", "超时超出 32 位"))?;
    let context = Box::into_raw(Box::new(WaitContext { iocp, overlapped }));
    let mut wait: HandleRaw = 0;
    // SAFETY: context 交给 Win32，注销时回收；callback 只 post 完成包。
    let ok = unsafe {
        sys::RegisterWaitForSingleObject(
            &mut wait,
            handle,
            Some(wait_callback),
            context.cast::<c_void>(),
            timeout,
            0,
        )
    };
    if ok == 0 {
        // SAFETY: 注册失败，context 仍由本函数拥有。
        drop(unsafe { Box::from_raw(context) });
        return Err(raise_win(instance, last_error()));
    }
    WAIT_CONTEXTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(wait, context as usize);
    Ok(instance.new_int(wait as i64))
}

#[allow(unsafe_code)]
pub(crate) fn unregister_wait_ex(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "_overlapped.UnregisterWaitEx", kwargs)?;
    let wait = int_arg(instance, "_overlapped.UnregisterWaitEx", args, 0)? as HandleRaw;
    let event = optional_int(instance, "_overlapped.UnregisterWaitEx", args, 1, -1)? as HandleRaw;
    // SAFETY: 等待句柄来自 RegisterWaitWithQueue。
    let _ = unsafe { sys::UnregisterWaitEx(wait, event) };
    let context = WAIT_CONTEXTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.remove(&wait));
    if let Some(context) = context {
        // SAFETY: 注册时 Box::into_raw 的唯一所有权；注销后回收。
        drop(unsafe { Box::from_raw(context as *mut WaitContext) });
    }
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_create_event(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "_overlapped.CreateEvent", kwargs)?;
    let manual_reset = optional_int(instance, "_overlapped.CreateEvent", args, 1, 0)? as i32;
    let initial_state = optional_int(instance, "_overlapped.CreateEvent", args, 2, 0)? as i32;
    // SAFETY: security/name 传 NULL（事件不命名）。
    let handle = unsafe {
        sys::CreateEventW(
            core::ptr::null_mut(),
            manual_reset,
            initial_state,
            core::ptr::null(),
        )
    };
    if handle == 0 {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_int(handle as i64))
}

#[allow(unsafe_code)]
pub(crate) fn set_event(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "SetEvent", kwargs)?;
    let (_, raw, kind) = entry_of(instance, int_arg(instance, "SetEvent", args, 0)?)?;
    if kind != HandleKind::Event {
        return Err(instance.raise_builtin_error("OSError", "[WinError 6] 句柄不是事件对象"));
    }
    // SAFETY: raw 来自本模块旁表（事件句柄）。
    if unsafe { sys::SetEvent(raw) } == 0 {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn reset_event(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "ResetEvent", kwargs)?;
    let (_, raw, kind) = entry_of(instance, int_arg(instance, "ResetEvent", args, 0)?)?;
    if kind != HandleKind::Event {
        return Err(instance.raise_builtin_error("OSError", "[WinError 6] 句柄不是事件对象"));
    }
    // SAFETY: 同上。
    if unsafe { sys::ResetEvent(raw) } == 0 {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn close_handle(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "CloseHandle", kwargs)?;
    let raw = release_handle(instance, int_arg(instance, "CloseHandle", args, 0)?)?;
    // SAFETY: raw 已从旁表摘下（只关一次）。
    if unsafe { sys::CloseHandle(raw) } == 0 {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn wait_for_single_object(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "WaitForSingleObject", kwargs)?;
    let raw = raw_handle(instance, int_arg(instance, "WaitForSingleObject", args, 0)?)?;
    let timeout = u32::try_from(int_arg(instance, "WaitForSingleObject", args, 1)?).map_err(|_| {
        instance.raise_builtin_error("OverflowError", "WaitForSingleObject 的超时超出 32 位")
    })?;
    // SAFETY: raw 来自旁表。
    let status = unsafe { sys::WaitForSingleObject(raw, timeout) };
    Ok(instance.new_int(i64::from(status)))
}

#[allow(unsafe_code)]
pub(crate) fn create_io_completion_port(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "CreateIoCompletionPort", kwargs)?;
    // 参数：file_handle（-1＝INVALID_HANDLE_VALUE）／existing iocp（0＝新建）／key／threads
    let file = int_arg(instance, "CreateIoCompletionPort", args, 0)?;
    let existing = optional_int(instance, "CreateIoCompletionPort", args, 1, 0)?;
    let key = optional_int(instance, "CreateIoCompletionPort", args, 2, 0)?;
    let threads = optional_int(instance, "CreateIoCompletionPort", args, 3, 0)?;
    let file_raw: HandleRaw = file as i32 as HandleRaw;
    let existing_raw: HandleRaw = if existing == 0 {
        0
    } else {
        entry_of(instance, existing)?.1
    };
    // SAFETY: 句柄来自调用方约定的 Win32 句柄值（INVALID_HANDLE_VALUE 或本模块旁表）。
    let handle = unsafe {
        sys::CreateIoCompletionPort(file_raw, existing_raw, key as usize, threads as u32)
    };
    if handle == 0 {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_int(store(handle, HandleKind::Iocp)))
}

#[allow(unsafe_code)]
pub(crate) fn post_queued_completion_status(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "PostQueuedCompletionStatus", kwargs)?;
    let (_, raw, kind) = entry_of(instance, int_arg(instance, "PostQueuedCompletionStatus", args, 0)?)?;
    if kind != HandleKind::Iocp {
        return Err(instance.raise_builtin_error("OSError", "[WinError 6] 句柄不是完成端口"));
    }
    let transferred = u32::try_from(int_arg(instance, "PostQueuedCompletionStatus", args, 1)?).map_err(|_| {
        instance.raise_builtin_error("OverflowError", "字节数超出 32 位")
    })?;
    let key = int_arg(instance, "PostQueuedCompletionStatus", args, 2)?;
    let overlapped = arg(instance, "PostQueuedCompletionStatus", args, 3)?;
    if !(overlapped == instance.singletons().none() || instance.int_value(overlapped) == Some(0)) {
        return Err(instance.raise_builtin_error(
            "NotImplementedError",
            "PostQueuedCompletionStatus 的 overlapped 参数只支持 None／0（§12.24 首批）",
        ));
    }
    // SAFETY: 同上；overlapped 传 NULL。
    if unsafe { sys::PostQueuedCompletionStatus(raw, transferred, key as usize, core::ptr::null_mut()) } == 0 {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn get_queued_completion_status(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "GetQueuedCompletionStatus", kwargs)?;
    let (_, raw, kind) = entry_of(instance, int_arg(instance, "GetQueuedCompletionStatus", args, 0)?)?;
    if kind != HandleKind::Iocp {
        return Err(instance.raise_builtin_error("OSError", "[WinError 6] 句柄不是完成端口"));
    }
    let timeout = u32::try_from(optional_int(instance, "GetQueuedCompletionStatus", args, 1, u32::MAX as i64)?)
        .map_err(|_| instance.raise_builtin_error("OverflowError", "超时超出 32 位"))?;
    let mut transferred: u32 = 0;
    let mut key: usize = 0;
    let mut overlapped: *mut OverlappedInner = core::ptr::null_mut();
    // SAFETY: 出参都是活局部量。
    let status = unsafe {
        sys::GetQueuedCompletionStatus(raw, &mut transferred, &mut key, &mut overlapped, timeout)
    };
    if status == 0 {
        return Err(raise_win(instance, last_error()));
    }
    if !overlapped.is_null() {
        return Err(instance.raise_builtin_error(
            "NotImplementedError",
            "GetQueuedCompletionStatus 的 overlapped 出参只支持 NULL（§12.24 首批）",
        ));
    }
    let overlapped_object = instance.new_none();
    Ok(instance.new_tuple(vec![
        instance.new_int(i64::from(transferred)),
        instance.new_int(key as i64),
        overlapped_object,
    ]))
}

#[allow(unsafe_code)]
pub(crate) fn get_last_error(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "GetLastError", kwargs)?;
    Ok(instance.new_int(i64::from(last_error())))
}

#[allow(unsafe_code)]
pub(crate) fn current_process_id(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "GetCurrentProcessId", kwargs)?;
    // SAFETY: 无参。
    Ok(instance.new_int(i64::from(unsafe { sys::GetCurrentProcessId() })))
}

#[allow(unsafe_code)]
pub(crate) fn current_thread_id(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "GetCurrentThreadId", kwargs)?;
    // SAFETY: 无参。
    Ok(instance.new_int(i64::from(unsafe { sys::GetCurrentThreadId() })))
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_module_create_iocp(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "_overlapped.CreateIoCompletionPort", kwargs)?;
    let file = int_arg(instance, "_overlapped.CreateIoCompletionPort", args, 0)? as HandleRaw;
    let existing = optional_int(instance, "_overlapped.CreateIoCompletionPort", args, 1, 0)? as HandleRaw;
    let key = optional_int(instance, "_overlapped.CreateIoCompletionPort", args, 2, 0)? as usize;
    let threads = optional_int(instance, "_overlapped.CreateIoCompletionPort", args, 3, 0)? as u32;
    // **先按原生 HANDLE 试**（pipe 等）；失败再按 socket provider 句柄解析。
    // 不能先解析：provider 句柄号段很低，可能与 pipe 原生 HANDLE 撞号。
    // SAFETY: 句柄按 Win32 契约；existing 为 0 或原生 IOCP。
    let mut handle = unsafe { sys::CreateIoCompletionPort(file, existing, key, threads) };
    if handle == 0 {
        if let Some(raw) = crate::net_windows::raw_socket_for_handle(file as i64) {
            // SAFETY: raw 是该 provider 句柄对应的原生 SOCKET。
            handle = unsafe { sys::CreateIoCompletionPort(raw as HandleRaw, existing, key, threads) };
        }
    }
    if handle == 0 {
        return Err(raise_win(instance, last_error()));
    }
    Ok(instance.new_int(handle as i64))
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_module_get_queued(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "_overlapped.GetQueuedCompletionStatus", kwargs)?;
    let iocp = int_arg(instance, "_overlapped.GetQueuedCompletionStatus", args, 0)? as HandleRaw;
    let timeout = u32::try_from(optional_int(instance, "_overlapped.GetQueuedCompletionStatus", args, 1, u32::MAX as i64)?)
        .map_err(|_| instance.raise_builtin_error("OverflowError", "超时超出 32 位"))?;
    let mut transferred: u32 = 0;
    let mut key: usize = 0;
    let mut overlapped: *mut OverlappedInner = core::ptr::null_mut();
    // SAFETY: 出参都是活局部量。
    let status = unsafe {
        sys::GetQueuedCompletionStatus(iocp, &mut transferred, &mut key, &mut overlapped, timeout)
    };
    if status == 0 {
        let code = last_error();
        if code == 258 {
            return Ok(instance.new_none());
        }
        // IOCP 失败但仍带 overlapped（典型 ERROR_OPERATION_ABORTED=995）：
        // 按 CPython `_overlapped.GetQueuedCompletionStatus` 返回四元组，让回调自己
        // 走 `getresult()` 的异常路径；这里不能直接抛。
        if overlapped.is_null() {
            return Err(raise_win(instance, code));
        }
        return Ok(instance.new_tuple(vec![
            instance.new_int(i64::from(code)),
            instance.new_int(i64::from(transferred)),
            instance.new_int(key as i64),
            instance.new_int(overlapped as usize as i64),
        ]));
    }
    Ok(instance.new_tuple(vec![
        instance.new_int(0),
        instance.new_int(i64::from(transferred)),
        instance.new_int(key as i64),
        instance.new_int(overlapped as usize as i64),
    ]))
}

// --------------------------------------------------------------------------- //
// `_overlapped.Overlapped` 类
// --------------------------------------------------------------------------- //

pub(crate) fn overlapped_ptr(instance: &Instance, this: NonNull<Header>) -> Result<*mut OverlappedMemory, ExecError> {
    let value = instance
        .attribute_optional_of(this, "_ptr")
        .ok()
        .flatten()
        .and_then(|object| instance.int_value(object))
        .ok_or_else(|| instance.raise_builtin_error("OSError", "Overlapped 对象已关闭"))?;
    let address = usize::try_from(value)
        .map_err(|_| instance.raise_builtin_error("OSError", "Overlapped 对象已关闭"))?;
    // `Close()` 之后 `_ptr` 置 0 ⇒ **0 必须当"已关闭"**（绝不能把 null 交给 `Box::from_raw`：
    // `NonNull::new_unchecked` 的 UB 检查会直接 abort——Windows CI 实测抓到）。
    if address == 0 {
        return Err(instance.raise_builtin_error("OSError", "Overlapped 对象已关闭"));
    }
    Ok(address as *mut OverlappedMemory)
}

pub(crate) fn set_bool_attr(instance: &Instance, this: NonNull<Header>, name: &str, value: bool) {
    set_int_attr(instance, this, name, i64::from(value));
}

pub(crate) fn set_int_attr(instance: &Instance, this: NonNull<Header>, name: &str, value: i64) {
    let object = instance.new_int(value);
    let _ = instance.set_attribute_value(this, name, object);
    instance.release(object);
}

/// 取 `self`（两种调用形态）：**方法调用**时在 `bound`；**类实例化**的 `__init__` 时是
/// 第一个位置实参（与 stdlib `_socket` 一族的约定一致）。
pub(crate) fn split_self<'a>(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &'a [NonNull<Header>],
) -> Result<(NonNull<Header>, &'a [NonNull<Header>]), ExecError> {
    match bound {
        Some(this) => Ok((this, args)),
        None => {
            let this = args.first().copied().ok_or_else(|| {
                instance.raise_builtin_error("TypeError", "缺少 self 实参")
            })?;
            Ok((this, &args[1..]))
        }
    }
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_init(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "Overlapped.__init__", kwargs)?;
    let (this, rest) = split_self(instance, bound, args)?;
    // 已有事件句柄则由调用方给（CPython 口径：`Overlapped(event)`；0 ⇒ 自己建一个）。
    let event = optional_int(instance, "Overlapped.__init__", rest, 0, 0)?;
    let (handle, owned) = if event == 0 {
        // SAFETY: 参数都是常量；返回句柄由本对象接管。
        let raw = unsafe { sys::CreateEventW(core::ptr::null_mut(), 1, 0, core::ptr::null()) };
        if raw == 0 {
            return Err(raise_win(instance, last_error()));
        }
        (raw, 1)
    } else {
        (event as HandleRaw, 0)
    };
    let memory = Box::new(OverlappedMemory {
        raw: OverlappedInner { event: handle, ..OverlappedInner::default() },
        buffer: Vec::new(),
        handle: 0,
        kind: 0,
        target: None,
        completed: None,
    });
    let address = Box::into_raw(memory) as usize;
    set_int_attr(instance, this, "_ptr", address as i64);
    // **`address` 必须是交给 Win32 的 `&mut raw` 地址**（IOCP 完成包回传的是它）；
    // `_ptr` 才是 `Box<OverlappedMemory>` 的地址（Close 时回收用）。两者可能因字段
    // 布局不同而不相等 —— 之前混用导致 `_cache` 键永远匹配不上完成包。
    // SAFETY: address 刚由 Box::into_raw 交出、仍存活。
    let raw_address = unsafe { core::ptr::addr_of_mut!((*(address as *mut OverlappedMemory)).raw) as usize };
    set_int_attr(instance, this, "address", raw_address as i64);
    set_int_attr(instance, this, "event", handle as i64);
    set_int_attr(instance, this, "_owned_event", owned);
    set_int_attr(instance, this, "pending", 0);
    Ok(instance.new_none())
}

#[allow(unsafe_code)]
pub(crate) fn overlapped_close(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "Overlapped.Close", kwargs)?;
    let (this, _rest) = split_self(instance, bound, args)?;
    let pointer = overlapped_ptr(instance, this)?;
    // SAFETY: pointer 来自 `Box::into_raw`，且 `_ptr` 清零保证只释放一次。
    let memory = unsafe { Box::from_raw(pointer) };
    if let Some(target) = memory.target {
        // 引用由本对象持有。
        instance.release(target);
    }
    if memory.raw.event != 0 {
        // 自己建的事件由自己关；外部给的事件不关（CPython 口径：调用方负责）。
        let owned = instance
            .attribute_optional_of(this, "_owned_event")
            .ok()
            .flatten()
            .and_then(|object| instance.int_value(object))
            .unwrap_or(0);
        if owned != 0 {
            // SAFETY: 句柄由本对象创建且尚未关闭。
            unsafe { sys::CloseHandle(memory.raw.event) };
        }
    }
    set_int_attr(instance, this, "_ptr", 0);
    Ok(instance.new_none())
}


#[allow(unsafe_code)]
pub(crate) fn overlapped_read_file(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    no_kwargs(instance, "Overlapped.ReadFile", kwargs)?;
    let (this, rest) = split_self(instance, bound, args)?;
    let handle = int_arg(instance, "Overlapped.ReadFile", rest, 0)? as HandleRaw;
    let size = int_arg(instance, "Overlapped.ReadFile", rest, 1)?;
    if size < 0 || size > u32::MAX as i64 {
        return Err(instance.raise_builtin_error("OverflowError", "ReadFile 的 size 越界"));
    }
    let memory = overlapped_ptr(instance, this)?;
    // SAFETY: memory 来自 Box；本对象在 Close 前一直持有。
    let memory = unsafe { &mut *memory };
    let mut buffer = vec![0u8; size as usize];
    let mut transferred = 0u32;
    let ok = unsafe {
        sys::ReadFile(
            handle,
            buffer.as_mut_ptr().cast::<c_void>(),
            size as u32,
            &mut transferred,
            &mut memory.raw,
        )
    };
    if ok == 0 {
        let code = last_error();
        // ERROR_IO_PENDING = 997：已投递，等完成；ERROR_BROKEN_PIPE 同步失败按 CPython
        // `do_ReadFile` 抛 BrokenPipeError（`asyncio` 的 `recv()` 会当 EOF）。
        if code == 109 {
            return Err(raise_broken_pipe(instance));
        }
        if code != 997 {
            return Err(raise_win(instance, code));
        }
    }
    memory.buffer = buffer;
    memory.handle = handle;
    memory.kind = 1;
    set_bool_attr(instance, this, "pending", true);
    Ok(instance.new_none())
}

