// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `chmod(name, mode)`：只映射"写位 → 只读属性"（`mode & 0o222 == 0` ⇒ readonly），其余位忽略。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_chmod(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    mode: u32,
    errno_out: *mut i32,
) -> CapStatus {
    let path = match host_path(name, len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    let meta = match std::fs::metadata(&path) {
        Ok(meta) => meta,
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            return CapStatus::Machine;
        }
    };
    let mut permissions = meta.permissions();
    permissions.set_readonly(mode & 0o222 == 0);
    match std::fs::set_permissions(&path, permissions) {
        Ok(()) => CapStatus::Ok,
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `utime(name, atime, mtime)`：**秒级**、跟随叶子（`File::set_times`；见模块文档第 5 条）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_utime(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    atime: i64,
    mtime: i64,
    errno_out: *mut i32,
) -> CapStatus {
    let path = match host_path(name, len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    match set_times_at(&path, time_of_secs(atime), time_of_secs(mtime), true) {
        Ok(()) => CapStatus::Ok,
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// **`utime_ns(name, atime_ns, mtime_ns)`**（round 109 追加槽）：纳秒级、**跟随**叶子。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_utime_ns(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    atime_ns: i64,
    mtime_ns: i64,
    errno_out: *mut i32,
) -> CapStatus {
    let path = match host_path(name, len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    match set_times_at(&path, time_of_ns(atime_ns), time_of_ns(mtime_ns), true) {
        Ok(()) => CapStatus::Ok,
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// **`lutime(name, atime_ns, mtime_ns)`**（round 109 追加槽）：**不跟随**最后一段符号链接
/// （打开链接自身：`FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT`）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_lutime(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    atime_ns: i64,
    mtime_ns: i64,
    errno_out: *mut i32,
) -> CapStatus {
    let path = match host_path(name, len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    match set_times_at(&path, time_of_ns(atime_ns), time_of_ns(mtime_ns), false) {
        Ok(()) => CapStatus::Ok,
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `stat_times(name)`（`CP-30` 的**追加槽**）：路径 ⇒ 时间戳纳秒。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_stat_times(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    out: *mut FileTimes,
    errno_out: *mut i32,
) -> CapStatus {
    let path = match host_path(name, len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    match std::fs::metadata(&path) {
        Ok(meta) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *out = times_of(&meta) };
            CapStatus::Ok
        }
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `read(file, n)` ⇒ 实际读到的字节数经 `out_len` 带回。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_read(
    state: *mut c_void,
    handle: Handle,
    out: *mut u8,
    capacity: usize,
    _wanted: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    use std::io::Read;
    if capacity == 0 {
        // SAFETY: 出参由调用方提供。
        unsafe { *out_len = 0 };
        return CapStatus::Ok;
    }
    if out.is_null() {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = fallback_errno("EFAULT") };
        return CapStatus::Machine;
    }
    // SAFETY: 同 `fs_open`。
    let provider = unsafe { &*(state as *const WindowsFs) };
    let mut files = provider.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(file) = files.get_mut(&handle.0) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = fallback_errno("EBADF") };
        return CapStatus::Machine;
    };
    // SAFETY: 缓冲区由调用方按 `capacity` 给出（上面已判空）。
    let buffer = unsafe { core::slice::from_raw_parts_mut(out, capacity) };
    match file.read(buffer) {
        Ok(read) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *out_len = read };
            CapStatus::Ok
        }
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `write(file, buf)`。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_write(
    state: *mut c_void,
    handle: Handle,
    buffer: *const u8,
    len: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    use std::io::Write;
    if len == 0 {
        // SAFETY: 出参由调用方提供。
        unsafe { *out_len = 0 };
        return CapStatus::Ok;
    }
    if buffer.is_null() {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = fallback_errno("EFAULT") };
        return CapStatus::Machine;
    }
    // **标准流句柄**（`1` ＝ `stdout`、`2` ＝ `stderr`）：不走句柄表（与 `fs_posix` 同口径；
    // `_io_module` 的 `STDOUT_HANDLE`／`STDERR_HANDLE` 直接当 provider 句柄用）。
    if handle.0 == 1 || handle.0 == 2 {
        // SAFETY: 缓冲区由调用方按 `len` 给出（上面已判空）。
        let bytes = unsafe { core::slice::from_raw_parts(buffer, len) };
        let outcome = if handle.0 == 1 {
            std::io::stdout().write_all(bytes).map(|()| len)
        } else {
            std::io::stderr().write_all(bytes).map(|()| len)
        };
        return match outcome {
            Ok(written) => {
                // SAFETY: 出参由调用方提供。
                unsafe { *out_len = written };
                CapStatus::Ok
            }
            Err(error) => {
                // SAFETY: 出参由调用方提供。
                unsafe { *errno_out = errno_of(&error) };
                CapStatus::Machine
            }
        };
    }
    // SAFETY: 同 `fs_open`。
    let provider = unsafe { &*(state as *const WindowsFs) };
    let mut files = provider.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(file) = files.get_mut(&handle.0) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = fallback_errno("EBADF") };
        return CapStatus::Machine;
    };
    // SAFETY: 缓冲区由调用方按 `len` 给出（上面已判空）。
    let bytes = unsafe { core::slice::from_raw_parts(buffer, len) };
    match file.write(bytes) {
        Ok(written) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *out_len = written };
            CapStatus::Ok
        }
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `seek(file, offset, whence)`（与 `fs_posix` 同口径：未知 `anchor` 按 `END` 处理）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_seek(
    state: *mut c_void,
    handle: Handle,
    offset: i64,
    anchor: i32,
    out: *mut u64,
    errno_out: *mut i32,
) -> CapStatus {
    use std::io::{Seek, SeekFrom};
    // SAFETY: 同 `fs_open`。
    let provider = unsafe { &*(state as *const WindowsFs) };
    let mut files = provider.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(file) = files.get_mut(&handle.0) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = fallback_errno("EBADF") };
        return CapStatus::Machine;
    };
    if anchor == whence::SET && offset < 0 {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = fallback_errno("EINVAL") };
        return CapStatus::Machine;
    }
    let from = match anchor {
        whence::SET => SeekFrom::Start(offset as u64),
        whence::CUR => SeekFrom::Current(offset),
        _ => SeekFrom::End(offset),
    };
    match file.seek(from) {
        Ok(position) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *out = position };
            CapStatus::Ok
        }
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `tell(file)`。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_tell(
    state: *mut c_void,
    handle: Handle,
    out: *mut u64,
    errno_out: *mut i32,
) -> CapStatus {
    use std::io::{Seek, SeekFrom};
    // SAFETY: 同 `fs_open`。
    let provider = unsafe { &*(state as *const WindowsFs) };
    let mut files = provider.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(file) = files.get_mut(&handle.0) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = fallback_errno("EBADF") };
        return CapStatus::Machine;
    };
    match file.seek(SeekFrom::Current(0)) {
        Ok(position) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *out = position };
            CapStatus::Ok
        }
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `truncate(file, size)`。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_truncate(
    state: *mut c_void,
    handle: Handle,
    size: u64,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同 `fs_open`。
    let provider = unsafe { &*(state as *const WindowsFs) };
    let files = provider.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(file) = files.get(&handle.0) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = fallback_errno("EBADF") };
        return CapStatus::Machine;
    };
    match file.set_len(size) {
        Ok(()) => CapStatus::Ok,
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `fsync(file)`。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_fsync(
    state: *mut c_void,
    handle: Handle,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同 `fs_open`。
    let provider = unsafe { &*(state as *const WindowsFs) };
    let files = provider.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(file) = files.get(&handle.0) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = fallback_errno("EBADF") };
        return CapStatus::Machine;
    };
    match file.sync_all() {
        Ok(()) => CapStatus::Ok,
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// **`pipe()`**（`PLAN §12.20` W3 补齐）：`CreatePipe` 造匿名管道，两端作为**不透明句柄**交出
/// （读端先、写端后）。句柄用 `std::fs::File::from_raw_handle` 接管 ⇒ 既有的 `fs_read`／
/// `fs_write`／`fs_close` 直接可用（读／写／释放语义与普通文件同一张表）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_pipe(
    state: *mut c_void,
    read_out: *mut Handle,
    write_out: *mut Handle,
    errno_out: *mut i32,
) -> CapStatus {
    use std::os::windows::io::FromRawHandle;
    if read_out.is_null() || write_out.is_null() {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = fallback_errno("EFAULT") };
        return CapStatus::Machine;
    }
    // SAFETY: 同 `fs_read`（只读地取 provider 状态）。
    let provider = unsafe { &*(state as *const WindowsFs) };
    let mut read_handle: isize = 0;
    let mut write_handle: isize = 0;
    // SAFETY: 两个出参都是活局部量；不继承、不给安全属性、默认 0 缓冲。
    let created = unsafe {
        kernel32::CreatePipe(&mut read_handle, &mut write_handle, core::ptr::null_mut(), 0)
    };
    if created == 0 {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = win32_errno(kernel32::GetLastError() as i32) };
        return CapStatus::Machine;
    }
    // SAFETY: `CreatePipe` 交出两份**新**句柄所有权，交给 `File` 接管（失败路径不会到这里）。
    let read_file = unsafe {
        std::fs::File::from_raw_handle(read_handle as std::os::windows::io::RawHandle)
    };
    // SAFETY: 同上。
    let write_file = unsafe {
        std::fs::File::from_raw_handle(write_handle as std::os::windows::io::RawHandle)
    };
    let read_id = provider.next.fetch_add(1, Ordering::Relaxed);
    let write_id = provider.next.fetch_add(1, Ordering::Relaxed);
    {
        let mut files = provider.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        files.insert(read_id, read_file);
        files.insert(write_id, write_file);
    }
    // SAFETY: 出参由调用方提供。
    unsafe {
        *read_out = Handle(read_id);
        *write_out = Handle(write_id);
    }
    CapStatus::Ok
}

/// `close(handle)`（`CP-17`：释放；**必须幂等**：已不在句柄表里也返回成功）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_close(
    state: *mut c_void,
    handle: Handle,
    _errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同 `fs_open`（只读地取句柄表）。
    let provider = unsafe { &*(state as *const WindowsFs) };
    let _removed = provider
        .files
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&handle.0);
    let _removed_path = provider
        .dir_paths
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&handle.0);
    CapStatus::Ok
}
