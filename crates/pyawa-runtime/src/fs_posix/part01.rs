// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
#[derive(Default)]
pub struct PosixFs {
    pub(crate) files: Mutex<HashMap<u64, std::fs::File>>,
    pub(crate) next: AtomicU64,
}

impl PosixFs {
    /// 新建一个 provider（句柄从 **3** 开始 ✓）。
    ///
    /// **句柄号段** ✓：`0` ＝ 无效 ✗；`1` ＝ `stdout` ✓、`2` ＝ `stderr` ✓（见 `fs_write` 的特判 ✓，
    /// `_io_module::STDOUT_HANDLE`／`STDERR_HANDLE` ✓）⇒ **真文件从 `3` 起** ✓。
    /// **真 bug**（task-18 实测）：先前从 `1` 起 ✗ ⇒ 进程里**头两个**打开的文件拿到的正是
    /// `1`／`2` 号 ✓ ⇒ 写落进 `stdout`／`stderr`（`with open(…)` 里数据跑到终端 ✓）、读报 `EBADF` ✓。
    pub fn new() -> Self {
        Self { files: Mutex::new(HashMap::new()), next: AtomicU64::new(3) }
    }

    /// 当前**打开着**的句柄数（`CP-17`／`CP-19` 的残留观察面；测试与诊断用）。
    ///
    /// 只数句柄表里的条目；标准流句柄 `1`／`2`（`fs_write` 特判）不计入。
    pub fn open_handle_count(&self) -> usize {
        self.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).len()
    }

    /// 本 provider 的 vtable（`CP-30`：带版本／尺寸字段；`state` 指回自己）。
    ///
    /// **调用方必须保证** `self` 活得比该 vtable 久（CLI 里就是一个栈上局部）。
    pub fn vtable(&self) -> CpFsVtable {
        CpFsVtable {
            // **`CP-30`／`AB-39`**：能力接口与嵌入 API／宿主对象契约**共用** `PA_ABI_VERSION`
            // （`ABI` 侧的注册校验由别的线接；这里只填对值）。
            version: pyawa_abi::PA_ABI_VERSION,
            size: core::mem::size_of::<CpFsVtable>() as u32,
            state: (self as *const Self).cast_mut().cast::<c_void>(),
            open: Some(fs_open),
            stat: Some(fs_stat),
            fstat: Some(fs_fstat),
            // P3-38 S3b-2：目录句柄列表（句柄 → 路径再 `read_dir`）与符号链接创建接上。
            listdir: Some(fs_listdir),
            mkdir: Some(fs_mkdir),
            rmdir: Some(fs_rmdir),
            unlink: Some(fs_unlink),
            rename: Some(fs_rename),
            readlink: Some(fs_readlink),
            symlink: Some(fs_symlink),
            chmod: Some(fs_chmod),
            utime: Some(fs_utime),
            read: Some(fs_read),
            write: Some(fs_write),
            seek: Some(fs_seek),
            tell: Some(fs_tell),
            truncate: Some(fs_truncate),
            fsync: Some(fs_fsync),
            close: Some(fs_close),
            // **`CP-30` 的追加槽**（`AB-41`：表尾追加 ⇒ `PA_ABI_MINOR` 1→2）：读文件时间戳，
            // 供 `os.stat_result` 的 `st_mtime` 一族（`linecache` 靠它判缓存新鲜度）。
            stat_times: Some(fs_stat_times),
            // **`P3-40` 的追加槽**（`AB-41`：表尾追加 ⇒ `PA_ABI_MINOR` 3→4）：`os.pipe` 的两端句柄。
            pipe: Some(fs_pipe),
            // **round 109 的追加槽**（`AB-41`：表尾追加 ⇒ `PA_ABI_MINOR` 4→5）：不跟随符号链接的
            // `utime`（`os.utime(..., follow_symlinks=False)`／`shutil.copy2` 的 symlink 分支 ✓）。
            lutime: Some(fs_lutime),
            // **round 109 追加槽**（`PA_ABI_MINOR` 5→6）：纳秒级、跟随叶子的 `utime` ✓。
            utime_ns: Some(fs_utime_ns),
        }
    }
}

/// 把 `io::Error` 折成 `errno`：优先用宿主的原生值；**没有**原生值的错误（例如名字含 NUL）
/// 借用 `EIO` —— 具体分类随 `posix` 面落地时再细化。
pub(crate) fn errno_of(error: &std::io::Error) -> i32 {
    match error.raw_os_error() {
        Some(value) => value,
        None => fallback_errno("EIO"),
    }
}

pub(crate) fn fallback_errno(name: &str) -> i32 {
    // 宿主 errno 表的**唯一真相**在 `pyawa-abi`（task-20 搬家；`pa_create` 也用它注入实例）。
    pyawa_abi::platform_errno::HOST_ERRNO
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, value)| *value as i32)
        .unwrap_or(0)
}

/// `name`／`len` 变成路径（**原始字节**：P3-38 S3b-2 起按 PEP 383 的宿主口径收非 UTF-8 字节）。
///
/// 宿主路径本来就是字节串；`std::os::unix::ffi::OsStrExt` 原样搬运 ⇒ 含 `0xff` 一类字节的
/// 文件名可真实工作。合法 UTF-8 路径的字节不变（零行为改动）。
/// 本线程 `errno` 指针（Linux／Android＝`__errno_location`，Darwin＝`__error`）。
#[allow(unsafe_code)]
pub(crate) fn errno_ptr() -> *mut i32 {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        unsafe extern "C" {
            fn __errno_location() -> *mut i32;
        }
        unsafe { __errno_location() }
    }
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "tvos", target_os = "watchos"))]
    {
        unsafe extern "C" {
            fn __error() -> *mut i32;
        }
        unsafe { __error() }
    }
}

#[allow(unsafe_code)]
pub(crate) fn path_of(name: *const u8, len: usize) -> Result<std::path::PathBuf, i32> {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: 调用方按 vtable 契约给出 `name`／`len`（`SPEC-c-abi.md` §7 的出参约定）。
    let bytes = unsafe { core::slice::from_raw_parts(name, len) };
    Ok(std::path::PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

/// 把打开着的目录句柄还原成可 `read_dir` 的路径。
///
/// Linux／Android 走 `/proc/self/fd/<fd>`；Darwin 没有该伪目录，改用 `fcntl(F_GETPATH)`。
#[allow(unsafe_code)]
pub(crate) fn path_for_open_fd(fd: i32) -> Result<std::path::PathBuf, i32> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        Ok(std::path::PathBuf::from(format!("/proc/self/fd/{fd}")))
    }
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "tvos", target_os = "watchos"))]
    {
        use std::os::unix::ffi::OsStrExt;
        // Darwin `F_GETPATH`＝50；缓冲按 `PATH_MAX`（1024）留足。
        const F_GETPATH: i32 = 50;
        let mut buf = [0u8; 1024];
        unsafe extern "C" {
            fn fcntl(fd: i32, cmd: i32, ...) -> i32;
        }
        // SAFETY: `buf` 是可写 PATH_MAX 缓冲；`F_GETPATH` 把绝对路径以 NUL 结尾写进去。
        let rc = unsafe { fcntl(fd, F_GETPATH, buf.as_mut_ptr()) };
        if rc != 0 {
            return Err(unsafe { *errno_ptr() });
        }
        let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Ok(std::path::PathBuf::from(std::ffi::OsStr::from_bytes(&buf[..len])))
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "tvos",
        target_os = "watchos"
    )))]
    {
        let _ = fd;
        Err(fallback_errno("ENOTSUP"))
    }
}

/// **目录名列表**（`listdir` 槽的共用实现）：`NUL` 分隔的两段式出参（`out_len` 回**总字节数**）。
///
/// `listdir` 的 ABI 收**句柄**（`open` 过的目录）⇒ 先还原成路径，再 `read_dir`
/// （`std` 的 `file_name()` 是 `OsStr` ⇒ 名字字节原样 ✓）。
#[allow(unsafe_code)]
pub(crate) fn listdir_names(state: *mut c_void, handle: Handle) -> Result<Vec<Vec<u8>>, i32> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: provider 由注册方保证活到 vtable 使用期（契约同 `PosixFs::vtable`）。
    let provider = unsafe { &*(state as *const PosixFs) };
    let fd = {
        let files = provider.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match files.get(&handle.0) {
            Some(file) => file.as_raw_fd(),
            None => return Err(fallback_errno("EBADF")),
        }
    };
    let directory = path_for_open_fd(fd)?;
    let entries = std::fs::read_dir(&directory).map_err(|error| errno_of(&error))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| errno_of(&error))?;
        // 只要文件名那一段（`read_dir` 的 `file_name()` 是 `OsStr`，字节原样 ✓）。
        names.push(entry.file_name().as_bytes().to_vec());
    }
    Ok(names)
}

/// `listdir(dir)`：**两段式出参**（`NUL` 分隔、`out_len` 回总字节数；带 pid 不冲突 ✓）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_listdir(
    state: *mut c_void,
    handle: Handle,
    out: *mut u8,
    capacity: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    let names = match listdir_names(state, handle) {
        Ok(names) => names,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    let mut blob = Vec::new();
    for name in &names {
        blob.extend_from_slice(name);
        blob.push(0);
    }
    let written = blob.len().min(capacity);
    if !out.is_null() && written > 0 {
        // SAFETY: `out` 由调用方按 `capacity` 给出；源与目标不重叠。
        unsafe { core::ptr::copy_nonoverlapping(blob.as_ptr(), out, written) };
    }
    // SAFETY: 出参由调用方提供。
    unsafe { *out_len = blob.len() };
    CapStatus::Ok
}

/// `symlink(target, name)`（真实符号链接；两边都按原始字节收 ✓）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_symlink(
    _state: *mut c_void,
    target: *const u8,
    target_len: usize,
    name: *const u8,
    name_len: usize,
    errno_out: *mut i32,
) -> CapStatus {
    let target_path = match path_of(target, target_len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    let name_path = match path_of(name, name_len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    match std::os::unix::fs::symlink(&target_path, &name_path) {
        Ok(()) => CapStatus::Ok,
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `open(name, flags, mode)`（`SPEC-capabilities.md` §9.1）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_open(
    state: *mut c_void,
    name: *const u8,
    len: usize,
    flags: i32,
    _mode: u32,
    out: *mut Handle,
    errno_out: *mut i32,
) -> CapStatus {
    let path = match path_of(name, len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    let mut options = std::fs::OpenOptions::new();
    let read = flags & 3 == open_flag::RDONLY || flags & 3 == open_flag::RDWR;
    let write = flags & 3 == open_flag::WRONLY || flags & 3 == open_flag::RDWR;
    options.read(read).write(write);
    if flags & open_flag::APPEND != 0 {
        options.append(true);
    }
    if flags & open_flag::TRUNC != 0 {
        options.truncate(true);
    }
    if flags & open_flag::CREAT != 0 {
        options.create(true);
    }
    // SAFETY: provider 状态由 `vtable()` 的 `state` 给出，且比 vtable 活得久。
    let provider = unsafe { &*(state as *const PosixFs) };
    match options.open(&path) {
        Ok(file) => {
            let id = provider.next.fetch_add(1, Ordering::Relaxed);
            provider.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(id, file);
            // SAFETY: 出参由调用方提供。
            unsafe { *out = Handle(id) };
            CapStatus::Ok
        }
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `stat(name)`。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_stat(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    out: *mut FileInfo,
    errno_out: *mut i32,
) -> CapStatus {
    let path = match path_of(name, len) {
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
            unsafe { *out = info_of(&meta) };
            CapStatus::Ok
        }
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `utimensat` 的本层封装（round 109）：`nofollow=false` ⇒ 跟随最后一段 ✓。
#[allow(unsafe_code)]
pub(crate) fn utimensat_path(path: &std::path::Path, atime_ns: i64, mtime_ns: i64, nofollow: bool) -> i32 {
    use std::os::unix::ffi::OsStrExt;
    #[repr(C)]
    struct Timespec {
        tv_sec: i64,
        tv_nsec: i64,
    }
    unsafe extern "C" {
        fn utimensat(
            dirfd: i32,
            pathname: *const core::ffi::c_char,
            times: *const Timespec,
            flags: i32,
        ) -> i32;
    }
    // Darwin：`AT_FDCWD=-2`，`AT_SYMLINK_NOFOLLOW=0x20`。
    // 其它 Unix（含 Linux／Android）：`AT_FDCWD=-100`，`AT_SYMLINK_NOFOLLOW=0x100`。
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "tvos", target_os = "watchos"))]
    const AT_FDCWD: i32 = -2;
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "tvos", target_os = "watchos"))]
    const AT_SYMLINK_NOFOLLOW: i32 = 0x20;
    #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "tvos", target_os = "watchos")))]
    const AT_FDCWD: i32 = -100;
    #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "tvos", target_os = "watchos")))]
    const AT_SYMLINK_NOFOLLOW: i32 = 0x100;
    let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return fallback_errno("EINVAL");
    };
    let times = [
        Timespec {
            tv_sec: atime_ns.div_euclid(1_000_000_000),
            tv_nsec: atime_ns.rem_euclid(1_000_000_000),
        },
        Timespec {
            tv_sec: mtime_ns.div_euclid(1_000_000_000),
            tv_nsec: mtime_ns.rem_euclid(1_000_000_000),
        },
    ];
    let flags = if nofollow { AT_SYMLINK_NOFOLLOW } else { 0 };
    // SAFETY: `c_path` 以 NUL 结尾且在本调用期间存活；`times` 两个元素；flags 合法。
    unsafe { utimensat(AT_FDCWD, c_path.as_ptr(), times.as_ptr(), flags) }
}

/// **`utime_ns(name, atime_ns, mtime_ns)`**（round 109 追加槽 ⇒ `PA_ABI_MINOR` 6）：
/// 跟随最后一段的纳秒级 `utime` ✓（`shutil.copystat` 的 ns 精度 ✓）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_utime_ns(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    atime_ns: i64,
    mtime_ns: i64,
    errno_out: *mut i32,
) -> CapStatus {
    let path = match path_of(name, len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    if utimensat_path(&path, atime_ns, mtime_ns, false) == 0 {
        return CapStatus::Ok;
    }
    // SAFETY: `errno_ptr` 返回本线程有效位置。
    let errno = unsafe { *errno_ptr() };
    // SAFETY: 出参由调用方提供。
    unsafe { *errno_out = errno };
    CapStatus::Machine
}

/// **`lutime(name, atime_ns, mtime_ns)`**（round 109 追加槽 ⇒ `PA_ABI_MINOR` 5）：**不跟随符号链接**
/// 的 `utime` ✓ —— Linux `utimensat(AT_FDCWD, path, times, AT_SYMLINK_NOFOLLOW)` ✓（纳秒级 ✓）。
/// 对接参照的 `os.utime(..., follow_symlinks=False)`（`shutil.copy2` 的 symlink 分支 ✓）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_lutime(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    atime_ns: i64,
    mtime_ns: i64,
    errno_out: *mut i32,
) -> CapStatus {
    let path = match path_of(name, len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    if utimensat_path(&path, atime_ns, mtime_ns, true) == 0 {
        return CapStatus::Ok;
    }
    // SAFETY: `errno_ptr` 返回本线程有效位置。
    let errno = unsafe { *errno_ptr() };
    // SAFETY: 出参由调用方提供。
    unsafe { *errno_out = errno };
    CapStatus::Machine
}

/// `utime(name, atime, mtime)`（round 107）：改宿主文件的访问／修改时间 ✓
/// （`std::fs::File::set_times`；秒级 ✓ —— ABI 只给秒，纳秒面随后补 ✓）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_utime(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    atime: i64,
    mtime: i64,
    errno_out: *mut i32,
) -> CapStatus {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    let path = match path_of(name, len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    let to_time = |seconds: i64| -> SystemTime {
        if seconds >= 0 {
            UNIX_EPOCH + Duration::from_secs(seconds as u64)
        } else {
            UNIX_EPOCH - Duration::from_secs(seconds.unsigned_abs())
        }
    };
    let times = std::fs::FileTimes::new()
        .set_accessed(to_time(atime))
        .set_modified(to_time(mtime));
    match std::fs::File::open(&path).and_then(|file| file.set_times(times)) {
        Ok(()) => CapStatus::Ok,
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `chmod(name, mode)`（round 97）：改宿主文件权限 ✓（`std::fs::set_permissions`，按 Unix 模式位 ✓）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_chmod(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    mode: u32,
    errno_out: *mut i32,
) -> CapStatus {
    use std::os::unix::fs::PermissionsExt;
    let path = match path_of(name, len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    match std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)) {
        Ok(()) => CapStatus::Ok,
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `stat_times(name)`（`CP-30` 的**追加槽**，`AB-41` 次版本 2）：路径 ⇒ 时间戳纳秒。
///
/// 三个时间**全部取自 `std::fs::metadata`**（平台集中点在这里，`DESIGN.md` §7）：
/// `accessed()`／`modified()`／`created()`。取不到（平台不支持、或时间早于 `UNIX_EPOCH`）
/// ⇒ 该字段如实给 `0`（不编造）。**注意** `created()` 在 Linux 上是 **birth time**（若文件系统
/// 支持；否则 `Err` ⇒ `0`），与参照 `st_ctime`（inode 变更时间）语义**不同**——本层没有
/// `statx` 封装前如实近似，只影响 `st_ctime`，不影响 `linecache` 用的 `st_mtime`。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_stat_times(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    out: *mut FileTimes,
    errno_out: *mut i32,
) -> CapStatus {
    let path = match path_of(name, len) {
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

/// `SystemTime` ⇒ Unix epoch 起的纳秒（取不到 ⇒ `0`，见 [`fs_stat_times`] 的注释）。
pub(crate) fn unix_ns(time: std::io::Result<std::time::SystemTime>) -> i64 {
    time.ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|duration| i64::try_from(duration.as_nanos()).ok())
        .unwrap_or(0)
}

pub(crate) fn times_of(meta: &std::fs::Metadata) -> FileTimes {
    FileTimes {
        atime_ns: unix_ns(meta.accessed()),
        mtime_ns: unix_ns(meta.modified()),
        ctime_ns: unix_ns(meta.created()),
    }
}

/// `fstat(file)`。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_fstat(
    state: *mut c_void,
    handle: Handle,
    out: *mut FileInfo,
    errno_out: *mut i32,
) -> CapStatus {
    // SAFETY: 同 `fs_open`。
    let provider = unsafe { &*(state as *const PosixFs) };
    let files = provider.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(file) = files.get(&handle.0) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = fallback_errno("EBADF") };
        return CapStatus::Machine;
    };
    match file.metadata() {
        Ok(meta) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *out = info_of(&meta) };
            CapStatus::Ok
        }
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

pub(crate) fn info_of(meta: &std::fs::Metadata) -> FileInfo {
    // **`st_mode`**：宿主的**原始 `st_mode`**（含文件类型位；`MetadataExt::mode()` 就是
    // `stat(2)` 的同一个字段）——stdlib 侧 `os.stat_result.st_mode` 直接照它报。task-19 的
    // 探针要求 `st_mode` 与参照同口径；先前这里恒填 `0` ✗ ⇒ `stat.S_ISDIR`／`os.path.isdir`
    // 一类全为假 ✗（`dev`／`ino` 仍是 `CP-23` 的保留面，本格不动）。
    use std::os::unix::fs::MetadataExt;
    FileInfo {
        size: meta.len(),
        mode: meta.mode(),
        is_dir: meta.is_dir(),
        // **真 `dev`／`ino`**（round 109）：照参照给宿主 `stat(2)` 的同名字段 ✓ —— 先前恒 0 ✗
        // ⇒ `os.path.samefile(f, d)` 对**任何**两个路径都给 True ✗（`shutil.move` 于是走
        // "直接 rename"分支 ⇒ `IsADirectoryError` ✗，官方 `test_shutil` 的 `TestMove` 11 个
        // 错误与 `TestWhich` 的连带失败都源于此 ✓）。`CP-23` 的 /proc 语义另说，这里只是如实报值 ✓。
        dev: meta.dev(),
        ino: meta.ino(),
    }
}

/// `mkdir(name, mode)`（`P3-40`：**真把 `mode` 交给内核** ✓ —— 先前的 `_mode` 丢掉了 ✗）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_mkdir(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    mode: u32,
    errno_out: *mut i32,
) -> CapStatus {
    use std::os::unix::ffi::OsStrExt;
    let path = match path_of(name, len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    // 走 `mkdir(2)`（不是 `create_dir`）：`mode` 语义与**平台 umask** 一致 ✓（参照同口径）。
    let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = fallback_errno("EINVAL") };
        return CapStatus::Machine;
    };
    // SAFETY: `c_path` 是以 NUL 结尾的有效 C 字符串，生命周期覆盖本次调用。
    let status = unsafe { sys::mkdir(c_path.as_ptr(), mode) };
    if status == 0 {
        CapStatus::Ok
    } else {
        let errno = std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or_else(|| fallback_errno("EIO"));
        // SAFETY: 出参由调用方提供。
        unsafe { *errno_out = errno };
        CapStatus::Machine
    }
}

/// `rmdir(name)`。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_rmdir(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    errno_out: *mut i32,
) -> CapStatus {
    let path = match path_of(name, len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    match std::fs::remove_dir(&path) {
        Ok(()) => CapStatus::Ok,
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `unlink(name)`。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_unlink(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    errno_out: *mut i32,
) -> CapStatus {
    let path = match path_of(name, len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    match std::fs::remove_file(&path) {
        Ok(()) => CapStatus::Ok,
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `rename(a, b)`。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_rename(
    _state: *mut c_void,
    from: *const u8,
    from_len: usize,
    to: *const u8,
    to_len: usize,
    errno_out: *mut i32,
) -> CapStatus {
    let source = match path_of(from, from_len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    let target = match path_of(to, to_len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    match std::fs::rename(&source, &target) {
        Ok(()) => CapStatus::Ok,
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

/// `readlink(name)` ⇒ 目标路径经 `out`／`out_len` 带回。
///
/// **两段式出参约定**（与 `listdir` 同款，见 `pyawa-core/src/instance/fs.rs::fs_readlink` 的调用侧）：
/// provider 只写 `min(目标总长, capacity)` 字节，`out_len` 回**目标的总长** ⇒ 总长超容量时调用方
/// 按新容量再要一次 ✓。**目标按字节原样回**（`std::os::unix` 的 `OsStrExt` ⇒ 非 UTF-8 也不丢 ✓；
/// 本 crate 是平台集中点，`CX-4` 不扫它 ✓）。
#[allow(unsafe_code)]
pub(crate) extern "C" fn fs_readlink(
    _state: *mut c_void,
    name: *const u8,
    len: usize,
    out: *mut u8,
    capacity: usize,
    out_len: *mut usize,
    errno_out: *mut i32,
) -> CapStatus {
    use std::os::unix::ffi::OsStrExt;
    let path = match path_of(name, len) {
        Ok(path) => path,
        Err(errno) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno };
            return CapStatus::Machine;
        }
    };
    match std::fs::read_link(&path) {
        Ok(target) => {
            let bytes = target.as_os_str().as_bytes();
            let written = bytes.len().min(capacity);
            if !out.is_null() && written > 0 {
                // SAFETY: `out` 由调用方按 `capacity` 给出；源与目标不重叠。
                unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), out, written) };
            }
            // SAFETY: 出参由调用方提供。
            unsafe { *out_len = bytes.len() };
            CapStatus::Ok
        }
        Err(error) => {
            // SAFETY: 出参由调用方提供。
            unsafe { *errno_out = errno_of(&error) };
            CapStatus::Machine
        }
    }
}

