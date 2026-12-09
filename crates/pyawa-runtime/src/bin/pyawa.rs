//! `pyawa` 命令行入口（最小版；`PLAN-milestones.md` 第 4 条第 ① 项）。
//!
//! ```text
//! pyawa <文件.py|文件.pyawa> [参数…]
//! pyawa check [--format=json] <文件…>     # 只编译不执行（LSP 线①；PLAN §10.1）
//! ```
//!
//! # 如实范围（**这是本版的边界，不是待办清单的省略**）
//!
//! - **能**：跑单个源文件、接收参数（**暂不暴露给脚本**，`sys` 未接线）、给退出码、
//!   报未捕获异常的类型／消息。
//! - **不能 `print`**：`CM-26` 要求 `print` 走 `sys.stdout → _io → fs` 域，**禁止**为手感临时绕开
//!   ⇒ 本版**不提供任何"打印"能力**；下面那句未捕获异常的诊断是**宿主侧**报错（与 `sys.stderr` 无关），
//!   落地 `sys`／`_io` 时会换成合规通道。
//! - **源文件经 `fs` 域读入**（`SPEC-capabilities.md` §9.1 的 `open`／`read`／`close`）——
//!   与后面 `print`／`site.py`（`IM-24`）／import 的 I/O（`IM-15`）走**同一条线**；
//!   本 crate 是平台集中点（`DESIGN.md` §7），真实实现见 [`pyawa_runtime::fs_posix`]。
//! - 退出码：`0` 成功；`1` 脚本异常／语法错；`2` 用法或宿主侧错误（读不到文件等）。
//! - 模式：`.pyawa` ⇒ `"pyawa"`（扩展模式）；其余 `.py` ⇒ `"python"`（纯 Python 模式，`IM-1`／`IM-3`）。

#![allow(unsafe_code)] // 按项开许可的替代：本文件全是 FFI 入口胶水（调用 `unsafe extern "C"`）

// **平台门控（`PLAN §12.23` 选项 A，2026-11-17）**：CLI 依赖真实能力域 provider；用
// `pyawa_runtime::{PlatformFs, PlatformClock, PlatformNet}` 类型别名做到**一份源码跨平台**
// （Unix ⇒ POSIX provider；Windows ⇒ Win32 provider）。wasm 不用 CLI（宿主入口是 ABI 导出，
// `§12.21` E3）⇒ 仍只对 wasm 目标隐藏。
#[cfg(not(target_family = "wasm"))]
mod host_cli {

use core::ffi::{c_char, c_void};
use pyawa_abi::capability::{PA_ASYNC_OK, PA_DOMAIN_CLOCK, PA_DOMAIN_FS, PA_DOMAIN_NET};
use pyawa_abi::{
    pa_setcapability, pa_setcapability_async,
    pa_create, pa_destroy, pa_errmsg, pa_exec_bytecode, pa_exec_string, pa_host,
    pa_set_memory_limit, pa_set_program_filename,
    pa_state, status, PA_ABI_SIZE, PA_ABI_VERSION,
};
use pyawa_capabilities::fs::CapStatus;
use pyawa_runtime::{PlatformClock, PlatformFs, PlatformNet};
use std::ffi::CString;

/// 用法／宿主侧错误的退出码（与脚本异常的 `1` 分开）。
const EXIT_HOST: i32 = 2;
/// 脚本异常／语法错。
const EXIT_SCRIPT: i32 = 1;

/// **宿主路径的原始字节**（P3-38 S3b-4；PEP 383 的宿主侧落点）。
fn path_bytes(path: &std::path::Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    {
        path.to_string_lossy().as_bytes().to_vec()
    }
}

/// **`OsStr` 的原始字节**（Unix 无损；Windows 按 UTF-8 lossy——宿主路径是 UTF-16）。
fn os_string_bytes(value: &std::ffi::OsStr) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        value.as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    {
        value.to_string_lossy().into_owned().into_bytes()
    }
}

/// **guest 名字节**（`CP-21` 的 guest 绝对空间；fs provider 只认这个形态）：
/// Unix 上宿主绝对路径本就以 `/` 开头、与 guest 同形；Windows 上 `D:\\a\\b` ⇒ `/D:/a/b`
/// （相对路径先按宿主 cwd 绝对化）。`read_through_fs` 走它（**不**用 `std::fs`，`IM-15`）。
fn guest_path_bytes(path: &std::path::Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        path_bytes(path)
    }
    #[cfg(not(unix))]
    {
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        };
        let unified = absolute.to_string_lossy().replace('\\', "/");
        if unified.starts_with('/') {
            unified.into_bytes()
        } else {
            format!("/{unified}").into_bytes()
        }
    }
}

/// 把原始字节按 `utf-8`＋`surrogateescape` 解成 **WTF-8 `str`**（**新引用**；解码不会失败）。
fn decode_wtf8(
    instance: &pyawa_core::Instance,
    bytes: &[u8],
) -> core::ptr::NonNull<pyawa_core::Header> {
    instance
        .decode_with_encoding_and_errors(bytes, "utf-8", "surrogateescape")
        .expect("utf-8／surrogateescape 解码不会失败")
}

/// 往模块命名空间写一个**新引用**值（`dict_set` 是借用口径 ⇒ 写完归还本函数那份）。
fn set_attribute(
    instance: &pyawa_core::Instance,
    namespace: core::ptr::NonNull<pyawa_core::Header>,
    name: &str,
    value: core::ptr::NonNull<pyawa_core::Header>,
) {
    instance.dict_set(namespace, name, value);
    instance.release(value);
}

use pyawa_core::compile::{check_source, CheckTier, Diagnostic, Mode};
use pyawa_runtime::pyac;

/// **崩溃点回溯器**（`PYAWA_SEGV_TRACE=1`，第 577 轮）：把段错误／总线错误／abort **变成可读栈** ✓。
///
/// 为什么必须有它 ✓（第 577 轮的实测链 ✓）：`meta_path_shapes` 那一族的 SIGSEGV **只在 harness 里出现** ✗
/// （`cargo test` 走 `.output()` 起子进程 ✓；同样脚本／路径／cwd 直跑 0/100+ 全绿 ✗），
/// 而 **gdb 一介入就"正常退出"** ✗（`meta_path_shapes` → `DictObject::entries` 的 `memcpy` ✓
/// 只在 gdb 关掉随机化时消失 ✓ ⇒ 与时序／布局强相关 ✓）⇒ 只能在**进程内**抓栈 ✓。
/// 处理器只在崩溃路径上跑 ✓ ⇒ 不拖慢正常执行 ✓（不影响被观测的行为 ✓）。
/// 开它之后 `cargo test` 的失败信息（子进程 stderr ✓）里就有符号化栈 ✓。
#[cfg(unix)]
fn install_segv_trace() {
    if std::env::var_os("PYAWA_SEGV_TRACE").is_none() {
        return;
    }
    unsafe extern "C" {
        fn signal(signum: core::ffi::c_int, handler: usize) -> usize;
        fn _exit(code: core::ffi::c_int) -> !;
    }
    unsafe extern "C" fn trace(signum: core::ffi::c_int) {
        let backtrace = std::backtrace::Backtrace::force_capture();
        eprintln!("[segv-trace] 信号 {signum}；回溯：\n{backtrace}");
        unsafe { _exit(128 + signum) }
    }
    for signum in [11 /* SEGV */, 7 /* BUS */, 6 /* ABRT */] {
        unsafe {
            signal(signum, trace as *const () as usize);
        }
    }
}

#[cfg(not(unix))]
fn install_segv_trace() {}

/// 从 `PYAWA_MEMORY_LIMIT` 读每实例内存配额（字节；支持 `K`／`M`／`G` 后缀，大小写不敏感）。
///
/// 宿主接缝的**示例实现**：正式宿主应经 ABI `pa_set_memory_limit` 自己决定（`AB-65`）✓；
/// 这里只为 CLI 演示／冒烟提供一个环境变量入口（不影响库内语义 ✓）。
fn memory_limit_from_env() -> Option<u64> {
    let text = std::env::var("PYAWA_MEMORY_LIMIT").ok()?;
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let (number, multiplier) = match text.as_bytes().last().copied() {
        Some(b'k') | Some(b'K') => (&text[..text.len() - 1], 1024u64),
        Some(b'm') | Some(b'M') => (&text[..text.len() - 1], 1024 * 1024),
        Some(b'g') | Some(b'G') => (&text[..text.len() - 1], 1024 * 1024 * 1024),
        _ => (text, 1),
    };
    number.trim().parse::<u64>().ok().map(|value| value.saturating_mul(multiplier))
}

/// **Windows CLI asyncio 默认策略 = CPython 默认（Proactor）**（`P4`，round 282）。
///
/// 2026-11-22 的 selector shim（`_WindowsSelectorEventLoopPolicy`）已删除：P1 文件/pipe、
/// P2 socket（AcceptEx/ConnectEx/BindLocal）、P3 subprocess 数据面已全部落地并进 main
/// （`docs/rounds/spikes/2026-11-22-proactor-dataplane-plan.md` 的 P4）。因此 CLI 不再改策略，
/// 直接用 `asyncio` 在 Windows 上的默认 Proactor；要回到 selector 可在脚本里显式
/// `_set_event_loop_policy(_WindowsSelectorEventLoopPolicy())`（保留为逃生口 ✓）。
/// **CLI Windows Proactor 兼容**：`Lib/asyncio/proactor_events.py` 的
/// `_ProactorBasePipeTransport._force_close()` 会读 `self._empty_waiter`，但基类
/// `__init__` 没有初始化它（CPython 3.14 里通常不会走到该路径）。Pyawa 的读传输在
/// EOF/close 时会走到 ⇒ 在运行时给基类补一个类属性 `None`，不改 `Lib/`。
#[cfg(windows)]
fn install_windows_proactor_compat(state: *mut pa_state) {
    const SRC: &[u8] = br#"import asyncio.proactor_events as __pa_pe
__pa_pe._ProactorBasePipeTransport._empty_waiter = None
"#;
    // SAFETY: state 刚由 pa_create 交回、仍存活；入口按 AB-59 契约传 C 串。
    let rc = unsafe {
        pa_exec_string(
            state,
            SRC.as_ptr().cast(),
            SRC.len() as isize,
            c"<pyawa-proactor-shim>".as_ptr(),
            c"python".as_ptr(),
            core::ptr::null(),
        )
    };
    if rc != status::PA_OK && std::env::var_os("PYAWA_PROACTOR_SHIM_DEBUG").is_some() {
        eprintln!("pyawa: proactor shim rc={rc}");
    }
}

/// **CLI Windows 兼容**：`subprocess` 在 Windows 上用 `io.open(fd, 'rb')` 包管道；
/// 本层 `io.open` 只接路径 ⇒ 这里给整数 fd 一个最小的二进制读对象（基于 `_winapi.ReadFile`）。
#[cfg(windows)]
fn install_windows_io_compat(state: *mut pa_state) {
    const SRC: &[u8] = br#"import io as __pa_io
__pa_orig_open = __pa_io.open
class __PaFdFile:
    def __init__(self, fd):
        self._fd = fd
        self._handle = __import__('msvcrt').get_osfhandle(fd)
        self.closed = False
    def read(self, n=-1):
        if n is None or n < 0:
            n = 1 << 20
        return __import__('_winapi').ReadFile(self._handle, n)
    def readable(self):
        return True
    def writable(self):
        return False
    def fileno(self):
        return self._fd
    def close(self):
        if not self.closed:
            self.closed = True
            try:
                __import__('msvcrt')._close(self._fd)
            except BaseException:
                pass
    def __enter__(self):
        return self
    def __exit__(self, *exc):
        self.close()
        return False
def __pa_open(file, mode='r', buffering=-1, encoding=None, errors=None,
              newline=None, closefd=True, opener=None):
    if isinstance(file, int):
        return __PaFdFile(file)
    return __pa_orig_open(file, mode, buffering, encoding, errors, newline, closefd, opener)
__pa_io.open = __pa_open
import os as __pa_os
__pa_orig_os_close = __pa_os.close
def __pa_os_close(fd):
    # synthetic fds from msvcrt.open_osfhandle start at 0x40000000; others use original close.
    if isinstance(fd, int) and fd >= 0x40000000:
        import msvcrt as __pa_msvcrt
        return __pa_msvcrt._close(fd)
    return __pa_orig_os_close(fd)
__pa_os.close = __pa_os_close
"#;
    // SAFETY: state 刚由 pa_create 交回、仍存活；入口按 AB-59 契约传 C 串。
    let rc = unsafe {
        pa_exec_string(
            state,
            SRC.as_ptr().cast(),
            SRC.len() as isize,
            c"<pyawa-io-shim>".as_ptr(),
            c"python".as_ptr(),
            core::ptr::null(),
        )
    };
    if rc != status::PA_OK && std::env::var_os("PYAWA_IO_SHIM_DEBUG").is_some() {
        eprintln!("pyawa: io shim rc={rc}");
    }
}

/// 为本进程选出默认主机名（注入 `PYAWA_HOSTNAME`）。
///
/// Linux 优先读 `/proc/sys/kernel/hostname`；否则（含 Darwin）调用 `gethostname(2)`。
fn default_hostname() -> String {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        if let Ok(text) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
    }
    let mut buf = [0u8; 256];
    unsafe extern "C" {
        fn gethostname(name: *mut core::ffi::c_char, len: usize) -> i32;
    }
    // SAFETY: 缓冲 256 字节；成功时以 NUL 结尾写入本机名。
    let rc = unsafe { gethostname(buf.as_mut_ptr().cast(), buf.len()) };
    if rc == 0 {
        let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        if let Ok(name) = std::str::from_utf8(&buf[..len]) {
            if !name.is_empty() {
                return name.to_owned();
            }
        }
    }
    "localhost".to_owned()
}

pub fn run() {
    install_segv_trace();
    // **大栈执行线程**（round 112）：本层 Python 调用是 Rust 递归 ✓ —— 主线程默认 8 MiB 栈；
    // 给执行线程开 **512 MiB** 栈以留余量 ✓（默认递归上限仍是保守的 `MAX_CALL_DEPTH=64` ✓，
    // 深容器 `repr` 仍按参照报 `RecursionError` ✓ —— 见 `repr_loop_crash_shapes` 的守卫 ✓）。
    // **默认递归上限 1000**（`PLAN §12.22` S2 后）：脚本→脚本调用走**显式帧栈**（堆上，不再吃
    // 原生栈）⇒ 可以对齐参照默认 1000；"原生（内建回调）→ 脚本"仍靠 Rust 递归 ⇒ **D1（round 289）**
    // 由本线程声明 `PYAWA_NATIVE_DEPTH=1000`（这条 512 MiB 线程栈承接它；未声明的宿主默认 64）。
    // SAFETY: 单线程启动阶段设环境变量。
    unsafe {
        // **外部可覆盖**（round 138 起）：默认 1000（S3 的参照口径）；调用方仍可设
        // `PYAWA_RECURSION_LIMIT`（上限由 `MAX_SAFE_RECURSION_LIMIT` 夹住）。
        if std::env::var_os("PYAWA_RECURSION_LIMIT").is_none() {
            std::env::set_var("PYAWA_RECURSION_LIMIT", "1000");
        }
        // **`D1`（round 289）**：本线程是 512 MiB 大栈 ⇒ 声明原生回调预算 1000（与参照对齐）；
        // 外部可覆盖（上限由 `MAX_SAFE_RECURSION_LIMIT` 夹住）。
        if std::env::var_os("PYAWA_NATIVE_DEPTH").is_none() {
            std::env::set_var("PYAWA_NATIVE_DEPTH", "1000");
        }
        // **编译期栈预算**（parser/emitter 递归守卫）：CLI 执行线程 512 MiB ⇒ 声明 64 MiB
        // （超限报参照同文案的 `MemoryError: Parser stack overflowed`，不再 abort）。
        if std::env::var_os("PYAWA_PARSE_STACK").is_none() {
            std::env::set_var("PYAWA_PARSE_STACK", "67108864");
        }
        // **主机名**（round 117）：`_socket.gethostname()` 的取值来源（stdlib 不碰文件系统 ✓）。
        // Linux 可读 `/proc/sys/kernel/hostname`；其它 Unix 走 `gethostname(2)`；失败给 `localhost`。
        if std::env::var_os("PYAWA_HOSTNAME").is_none() {
            let hostname = default_hostname();
            std::env::set_var("PYAWA_HOSTNAME", hostname);
        }
    }
    let builder = std::thread::Builder::new().stack_size(512 * 1024 * 1024);
    if let Ok(handle) = builder.spawn(real_main) {
        let _ = handle.join();
        return;
    }
    real_main();
}

fn real_main() {
    install_segv_trace();
    let mut arguments = std::env::args_os().skip(1);
    let Some(first) = arguments.next() else {
        usage("缺文件参数");
        std::process::exit(EXIT_HOST);
    };
    // **`pyawa check`**（LSP 线①；PLAN §10.1）：只编译不执行、批量诊断。
    if first == std::ffi::OsStr::new("check") {
        std::process::exit(run_check(arguments));
    }
    // **`-c 代码`**（round 111）：`test.support.script_helper.assert_python_ok('-c', code)` 一族
    // （`test_list.test_deopt_from_append_list` ✓）与 `-c` 冒烟都需要 ✓。`-c` 的代码**不落盘**
    // （不写 `.pyac` 产物 ✓），路径名照参照给 `-c`（`sys.argv[0]` 由上层按 `-c` 约定处理 ✓）。
    let from_code = first == std::ffi::OsStr::new("-c");
    let (path, inline_source) = if from_code {
        let Some(code) = arguments.next() else {
            usage("-c 缺代码参数");
            std::process::exit(EXIT_HOST);
        };
        let code_bytes = os_string_bytes(&code);
        let text = String::from_utf8_lossy(&code_bytes).into_owned();
        (std::path::PathBuf::from("<string>"), Some(text))
    } else {
        (std::path::PathBuf::from(first), None)
    };
    let script_arguments: Vec<std::ffi::OsString> = arguments.collect();
    let mode = if from_code {
        "python"
    } else {
        match path.extension().and_then(|extension| extension.to_str()) {
            Some("pyawa") => "pyawa",
            Some("py") => "python",
            _ => {
                usage("只接 `.py`／`.pyawa`");
                std::process::exit(EXIT_HOST);
            }
        }
    };

    // 源文件**经 `fs` 域**读入（与 `print`／`site.py`／import 同一条线 ✓）
    let provider = PlatformFs::new();
    let vtable = provider.vtable();
    // **`clock` 域**（第 317 轮）：`time` 模块的 `time()`／`monotonic()` 一族经它取 ✓
    //（`SPEC-capabilities.md` §4 表第四项；分类是"可异步化" ✓）。
    let clock_provider = PlatformClock::new();
    let clock_vtable = clock_provider.vtable();
    // **`net` 域**（`P3-29` 首片）：`_socket` 的 `socketpair` 真 I/O 经它 ✓
    // （`SPEC-capabilities.md` §4 表第二项；`CP-38`；分类"可异步化" ✓）。
    let net_provider = PlatformNet::new();
    let net_vtable = net_provider.vtable();
    let source = match inline_source {
        Some(source) => source,
        None => match read_through_fs(&vtable, &path) {
            Ok(source) => source,
            Err(message) => {
                eprintln!("pyawa: {message}");
                std::process::exit(EXIT_HOST);
            }
        },
    };

    // **`pa_host.capabilities` 只传空**：那个指针**不带长度** ✗ ⇒ 宿主若放一个短数组，
    // 任何"按 `DOMAIN_COUNT` 定长读"的实现都会越界（第 90 轮实测：C 示例宿主 `m1.c` 上
    // `SIGABRT` ✓）。注册一律走**按域**的 `pa_setcapability*`（`AB-33`／`AB-34` ✓）。
    let host = pa_host {
        abi_size: PA_ABI_SIZE,
        abi_version: PA_ABI_VERSION,
        capabilities: core::ptr::null(),
    };
    let mut state: *mut pa_state = core::ptr::null_mut();
    // SAFETY: 按 `AB-8`／`AB-43` 的契约传宿主结构；`slots`／`vtable`／`provider` 都活到本函数末尾。
    let created = unsafe { pa_create(&host, &mut state) };
    if created != status::PA_OK {
        eprintln!("pyawa: 建实例失败（状态 {created}）");
        std::process::exit(EXIT_HOST);
    }

    // **每实例内存配额**（OM-3 扩；宿主接缝示例）：`PYAWA_MEMORY_LIMIT` 以字节为单位，可带
    // K/M/G 后缀（如 `64M`）。沙箱宿主用它把"一个脚本把宿主 RSS 撑大"变成脚本内可捕获的
    // MemoryError ✓（正式宿主应直接调 ABI `pa_set_memory_limit`，`AB-65`）。
    if let Some(limit) = memory_limit_from_env() {
        // SAFETY: `state` 刚建成功、尚未销毁。
        let quota_status = unsafe { pa_set_memory_limit(state, limit) };
        if quota_status != status::PA_OK {
            eprintln!("pyawa: 设置内存配额失败（状态 {quota_status}）");
            std::process::exit(EXIT_HOST);
        }
    }

    // 能力注册（`AB-32`／`AB-33`／`AB-34`：按域注册、必须带异步分类 ✓）
    let implementation =
        (&vtable as *const pyawa_capabilities::fs::CpFsVtable).cast::<c_void>();
    // SAFETY: `state` 刚建成功；域号／分类取值都在表内。
    let async_status =
        unsafe { pa_setcapability_async(state, PA_DOMAIN_FS, PA_ASYNC_OK) };
    // SAFETY: 同上；`implementation` 指向活到本函数末尾的 vtable。
    let registered = unsafe { pa_setcapability(state, PA_DOMAIN_FS, implementation) };
    // **`clock` 域注册**（同一手法 ✓）
    let clock_implementation =
        (&clock_vtable as *const pyawa_capabilities::clock::CpClockVtable).cast::<c_void>();
    // SAFETY: `state` 已建成功；域号／分类取值都在表内。
    let clock_async = unsafe { pa_setcapability_async(state, PA_DOMAIN_CLOCK, PA_ASYNC_OK) };
    // SAFETY: 同上；`clock_implementation` 指向活到本函数末尾的 vtable。
    let clock_registered =
        unsafe { pa_setcapability(state, PA_DOMAIN_CLOCK, clock_implementation) };
    if clock_async != status::PA_OK || clock_registered != status::PA_OK {
        eprintln!("pyawa: `clock` 域注册失败");
        std::process::exit(EXIT_HOST);
    }
    // **`net` 域注册**（同一手法 ✓）
    let net_implementation =
        (&net_vtable as *const pyawa_capabilities::net::CpNetVtable).cast::<c_void>();
    // SAFETY: `state` 已建成功；域号／分类取值都在表内。
    let net_async = unsafe { pa_setcapability_async(state, PA_DOMAIN_NET, PA_ASYNC_OK) };
    // SAFETY: 同上；`net_implementation` 指向活到本函数末尾的 vtable。
    let net_registered = unsafe { pa_setcapability(state, PA_DOMAIN_NET, net_implementation) };
    if net_async != status::PA_OK || net_registered != status::PA_OK {
        eprintln!("pyawa: `net` 域注册失败");
        std::process::exit(EXIT_HOST);
    }
    if async_status != status::PA_OK || registered != status::PA_OK {
        eprintln!("pyawa: 能力注册失败（分类 {async_status}／实现 {registered}）");
        std::process::exit(EXIT_HOST);
    }

    // **组合根装配**（`CM-14`）：内建名字空间 ＋ `sys`（含 `stdout`／`stderr`）；并把那个
    // `sys.stdout` 对象放进内建名字空间 ⇒ `print` 的目的地就是它 ✓
    // （`CM-26`：`print` ⇒ `sys.stdout` ⇒ `_io` 文本层 ⇒ `fs` 域的 `write` ✓，**不设临时 sink** ✓）。
    // SAFETY: `state` 由 `pa_create` 交回，活到本函数末尾 ✓。
    let state_ref = unsafe { &*state };
    let instance = state_ref.instance();
    // **JIT（`ADR-006`／`DESIGN-JIT` §8 阶段 2）**：默认不装；`PYAWA_JIT=1` 才装入口，
    // `PYAWA_NO_JIT=1` 压过它（`G6`）。阶段 2 只计数与判谓词、入口恒 `Fallback`
    // ⇒ 装了也与纯解释器逐字节相同。
    #[cfg(not(target_arch = "wasm32"))]
    let jit_installed = pyawa_jit::install(instance);
    #[cfg(target_arch = "wasm32")]
    let jit_installed = false;
    // **`sys.argv` 走字节**（PEP 383）：参数从 `OsString` 取原始字节，稍后按
    // utf-8＋surrogateescape 解成 WTF-8 `str`；`program_name` 只作为**编译期 chunk 名**
    // （编译器收 `&str`，非 UTF-8 时如实 lossy，见报告）。
    let program_bytes = path_bytes(&path);
    let script_argument_bytes: Vec<Vec<u8>> = script_arguments
        .iter()
        .map(|argument| {
            #[cfg(unix)]
            {
                use std::os::unix::ffi::OsStrExt;
                argument.as_os_str().as_bytes().to_vec()
            }
            #[cfg(not(unix))]
            {
                argument.to_string_lossy().as_bytes().to_vec()
            }
        })
        .collect();
    let program_name = path.to_string_lossy().into_owned();
    let script_arguments_text: Vec<String> = script_argument_bytes
        .iter()
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .collect();
    // 平台常量（`errno` 一族）**已由 `pa_create` 注入**（task-20 ✓，一处真相：CLI／语料 harness／
    // C 宿主同源）⇒ 这里**不再**手动补（第 134 轮那段手注入已删 ✓）。
    pyawa_stdlib::install(instance, &program_name, &script_arguments_text);
    // CLI 是**便利装配路径**（与 `paL_newstate` 同口径）：Windows 上装真实注册表实现
    // （`PLAN §12.24`；平台 FFI 在 `pyawa-runtime::win32_reg`，本文件不碰 FFI）。
    #[cfg(windows)]
    pyawa_runtime::win32_reg::install(instance);
    #[cfg(windows)]
    pyawa_runtime::win32_overlapped::install(instance);
    #[cfg(windows)]
    if std::env::var_os("PYAWA_NO_PROACTOR_SIGNAL_COMPAT").is_none() {
        pyawa_runtime::win32_overlapped::install_proactor_signal_compat(instance);
    }
    #[cfg(windows)]
    pyawa_runtime::win32_overlapped::install_cli_msvcrt_compat(instance);
    // Windows CLI：asyncio 用平台默认策略（Proactor，`P4`）；下面的兼容层在平台模块覆盖
    // 之后安装，避免 asyncio 导入期抓到 `_signal.set_wakeup_fd` 的旧桩。
    #[cfg(windows)]
    install_windows_io_compat(state);
    #[cfg(windows)]
    install_windows_proactor_compat(state);
    // **`sys.argv`／`sys.executable`／`sys.orig_argv` 的字节口径**（P3-38 S3b-4）：
    // `install` 那条路收 `&[String]`（组合根既有签名）⇒ 非 UTF-8 参数会被 lossy ✗；
    // 这里按 PEP 383 用 WTF-8 `str` **直接覆盖**（含孤立代理的参数 ⇒ `'\udcff'` 一类）。
    if let Some(sys_object) = instance
        .modules()
        .and_then(|modules| instance.dict_get(modules, "sys"))
    {
        if let Some(namespace) = pyawa_core::mounted_instance_dict(instance, sys_object) {
            let mut argv_items: Vec<core::ptr::NonNull<pyawa_core::Header>> =
                Vec::with_capacity(script_argument_bytes.len() + 1);
            argv_items.push(decode_wtf8(instance, &program_bytes));
            for bytes in &script_argument_bytes {
                argv_items.push(decode_wtf8(instance, bytes));
            }
            let argv = instance.new_list(argv_items);
            set_attribute(instance, namespace, "argv", argv);
            // 参照：`sys.orig_argv = [解释器, 脚本, 参数…]`；`sys.executable` = 解释器路径。
            if let Ok(executable) = std::env::current_exe() {
                let executable_bytes = path_bytes(&executable);
                let executable_value = decode_wtf8(instance, &executable_bytes);
                set_attribute(instance, namespace, "executable", executable_value);
                let mut orig_items: Vec<core::ptr::NonNull<pyawa_core::Header>> =
                    Vec::with_capacity(script_argument_bytes.len() + 2);
                orig_items.push(decode_wtf8(instance, &executable_bytes));
                orig_items.push(decode_wtf8(instance, &program_bytes));
                for bytes in &script_argument_bytes {
                    orig_items.push(decode_wtf8(instance, bytes));
                }
                let orig_argv = instance.new_list(orig_items);
                set_attribute(instance, namespace, "orig_argv", orig_argv);
            }
        }
    }

    // **脚本本体的 `__file__`**（第 407 轮，task-14 ✓）：参照口径＝**命令行给的路径原样**
    // （`python3 t.py` ⇒ `"t.py"`、`python3 /abs/t.py` ⇒ `"/abs/t.py"` ✓，**不** canonicalize ✗）。
    // 走**既有 ABI 入口**（`pa_pushstring` ＋ `pa_setglobal` ✓，不扩 ABI 面 ✓）：两条执行路
    // （`.pyac` 的 `pa_exec_bytecode` 与回退的 `pa_exec_string`）都读**同一份** `state.globals` ✓。
    // **Rust 侧模块没有 `__file__`** 的口径不动 ✓（那是 import 加载器的事，参照的 builtin 模块同理 ✓）。
    {
        // 参照实测（3.14）：**脚本的 `__file__` 是绝对路径** ✓（`python3 t.py` ⇒ `/…/t.py`）；
        // 但**不解析符号链接** ✗（`ln -s zz.py link.py && python3 link.py` ⇒ `…/link.py` ✓）
        // ⇒ 用"cwd ＋ 词法消去 `.`／`..`"，**不** canonicalize ✓（与 `os.path.abspath` 同口径；
        // `sys.argv[0]` 仍保持命令行原样 ✓）。
        // **P3-38 S3b-4**：路径按**原始字节**（PEP 383）→ WTF-8 `str` 直接写脚本全局。
        // C 面 `pa_pushstring`／`pa_setglobal` 只收 UTF-8 字符串 ✗ ⇒ 含孤立代理的路径
        // 无法经 C 面表达（如实偏差）；这里用 ABI 的 Rust 级 `globals()` 访问器装真值 ✓。
        let file_for_script = absolute_script_path(&path);
        let file_bytes = path_bytes(&file_for_script);
        let file_value = decode_wtf8(instance, &file_bytes);
        instance.dict_set(state_ref.globals(), "__file__", file_value);
        instance.release(file_value);
    }

    // **`.pyac` 容器 ＋ 两步陈旧判定接进运行路径**（第 405 轮；`IM-18`…`IM-21`）：
    //   ① **按名字精确查找**产物（`artifact_path`：别的版本／模式留下的产物**连读都不读** ✓）；
    //   ② 命中就比头部（长度＋指纹＋模式／优化级／档位）⇒ `Fresh` 直接装载 ✓；
    //      缺失／`Stale`／读不出来 ⇒ 编译并写产物 ✓。
    // 两条路都**经 `pa_exec_bytecode`** 执行 ✓ ⇒ 容器与陈旧判定在**运行路径**上真的被用 ✓
    //（这是 `P3-12` 的交付物 ✓；与 `CM-15` 的 import 比例无关 ✓）。
    let version = pyawa_core::opcode_metadata::INSTRUCTION_SET_VERSION;
    let mode_byte = if mode == "python" {
        pyac::MODE_PURE
    } else {
        pyac::MODE_EXTENDED
    };
    let (tier, optimization) = (0u8, 0u8);
    let directory = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "script.py".to_owned());
    let artifact = pyac::artifact_path(directory, &file_name, version);
    let source_bytes = source.as_bytes();
    let compile_and_write = || -> Option<Vec<u8>> {
        let unit = pyawa_core::compile::compile(
            &source,
            &program_name,
            if mode_byte == pyac::MODE_PURE {
                Mode::PurePython
            } else {
                Mode::Extension
            },
            CheckTier::Shallow,
            optimization,
        )
        .ok()?;
        let code = pyawa_core::pyac::encode_unit(&unit);
        // 写产物：**失败不致命** ✓（下一轮重编；只影响性能，不影响语义 ✓）
        let _ = pyac::write(
            directory,
            &file_name,
            version,
            mode_byte,
            optimization,
            tier,
            source_bytes,
            &code,
        );
        Some(pyawa_core::pyac::encode(
            mode_byte,
            optimization,
            tier,
            source_bytes,
            &code,
            version,
        ))
    };
    // ① 按名字精确查找：`Fresh` 才读盘 ✓（缺失／`Stale`／读不出来 ⇒ 走编译 ✓）
    let fresh = match pyac::staleness(
        &artifact,
        mode_byte,
        optimization,
        tier,
        source_bytes,
        version,
    ) {
        pyac::Staleness::Fresh => std::fs::read(&artifact).ok(),
        _ => None,
    };
    // `-c`：**不写也不读产物** ✓（`<string>` 没有落盘位置 ✓）。
    let product = if from_code {
        None
    } else {
        fresh.or_else(&compile_and_write)
    };
    // **`co_filename` 的来源**（round 176）：参照里 CLI 脚本的 `f_code.co_filename` 就是**脚本路径** ✓
    // （`test_frame.ReprTest.test_repr` 逐字断言 ✓）；本层先前全写死 `<pyawa-test>` ✗。
    // SAFETY: `program_name` 在本栈上活着；`state` 由 `pa_create` 交回 ✓。
    unsafe {
        pa_set_program_filename(
            state,
            program_name.as_ptr().cast::<c_char>(),
            program_name.len() as isize,
        );
    }
    // **`linecache` 注册运行脚本源码**（round 189）：试过（把源码按占位名 `<pyawa-test>` 注册进
    // `linecache.cache`）——`traceback.extract_tb(...).line` 立刻有文本 ✓，但 `inspect` 也会因此
    // **找得到源码** ⇒ 走 `ast.parse`（本层只接线签名面）⇒ **大片 unimplemented abort** ✗
    // （与 round 178 的嵌套真文件名同一个雷 ✓）。**本轮撤回**：先补 AST 解析再开这一步 ✓
    // （已登记进 NEXT；`test_exception_locations` 两档要 `f.line`，所以也压在 AST 上 ✓）。
    let run_bytecode = |bytes: &Vec<u8>| unsafe {
        // SAFETY: 产物字节在本栈上活着；`state` 由 `pa_create` 交回 ✓。
        pa_exec_bytecode(state, bytes.as_ptr().cast::<c_void>(), bytes.len() as isize)
    };
    let fallback_string = || {
        let source_c =
            CString::new(source.clone()).unwrap_or_else(|_| CString::new("").expect("空串可用"));
        let mode_c = CString::new(mode).expect("模式名是 ASCII");
        // SAFETY: 源码与模式名都是 NUL 结尾的 `CString`；`opts` 传 NULL（`AB-60`／`AB-61`）。
        unsafe {
            pa_exec_string(
                state,
                source_c.as_ptr(),
                -1,
                core::ptr::null(),
                mode_c.as_ptr().cast::<c_char>(),
                core::ptr::null(),
            )
        }
    };
    let executed = match product {
        Some(bytes) => {
            let first = run_bytecode(&bytes);
            if first == status::PA_ERR_INVALID {
                // 产物**读不出来**（并发写坏／损坏／版本不符 ✗）⇒ **按陈旧处理** ✓：重编、重写、再跑 ✓
                // （否则只因为一个坏产物就报"未捕获"，比不用产物还糟 ✗）。
                match compile_and_write() {
                    Some(refreshed) => run_bytecode(&refreshed),
                    None => fallback_string(),
                }
            } else {
                first
            }
        }
        None => fallback_string(),
    };
    let exit = if executed == status::PA_OK {
        0
    } else {
        // **未捕获的 `SystemExit` 决定进程退出码**（`P3-32`，参照 3.14.4 实测口径）：
        // `sys.exit(n)`／`raise SystemExit(n)` ⇒ 退出码 n；无实参／`None` ⇒ 0；
        // 非 `int` 载荷 ⇒ `str(载荷)` 打到 stderr、码 1。**它不是错误** ⇒ 不打"未捕获"诊断。
        // **先读异常再 `pa_destroy`**：`pending_exception` 是实例状态，销毁后不可再用。
        let pending = state_ref.instance().pending_exception();
        match pending.and_then(|exception| {
            pyawa_core::executor::uncaught_system_exit(state_ref.instance(), exception)
        }) {
            Some(pyawa_core::executor::ExitDisposition::Code(code)) => code as i32,
            Some(pyawa_core::executor::ExitDisposition::Message(message)) => {
                eprintln!("{message}");
                EXIT_SCRIPT
            }
            // 不是 `SystemExit` ⇒ 维持原有的宿主侧诊断
            None => {
                // 宿主侧诊断（**不是** `sys.stderr`；`print`／`sys` 落地后替换为合规通道）
                let pointer = unsafe { pa_errmsg(state) };
                let message = if pointer.is_null() {
                    String::new()
                } else {
                    unsafe { core::ffi::CStr::from_ptr(pointer) }.to_string_lossy().into_owned()
                };
                eprintln!("pyawa: 未捕获（状态 {executed}）：{message}");
                EXIT_SCRIPT
            }
        }
    };
    // **JIT 台账**（`PYAWA_JIT_TRACE=1`）：必须在 `pa_destroy` 之前（台账与实例同寿命）。
    // 写 `stderr`：不污染被测程序的 stdout（`G1` 的逐字节口径）。
    #[cfg(not(target_arch = "wasm32"))]
    if jit_installed && pyawa_jit::trace_requested() {
        let mut stderr = std::io::stderr();
        if let Err(error) = pyawa_jit::write_report(&mut stderr) {
            eprintln!("pyawa: 写 JIT 台账失败：{error}");
        }
    }
    // 实参已经装进 `sys.argv` ✓（第 97 轮起不再是「收了没用」✓；`argv[0]` 是脚本路径 ✓）
    unsafe { pa_destroy(state) };
    std::process::exit(exit);
}

/// 经 `fs` 域 vtable 读一个文件（`open` → `read` → `close`）。
fn read_through_fs(
    vtable: &pyawa_capabilities::fs::CpFsVtable,
    path: &std::path::Path,
) -> Result<String, String> {
    let (Some(open), Some(read), Some(close)) = (vtable.open, vtable.read, vtable.close) else {
        return Err("`fs` 域的读槽位未提供".to_owned());
    };
    let name = guest_path_bytes(path);
    let mut handle = pyawa_capabilities::fs::Handle(0);
    let mut errno = 0i32;
    let status = open(
        vtable.state,
        name.as_ptr(),
        name.len(),
        pyawa_capabilities::fs::open_flag::RDONLY,
        0,
        &mut handle,
        &mut errno,
    );
    if status != CapStatus::Ok {
        return Err(format!("打不开 {}（状态 {status:?}，errno {errno}）", path.display()));
    }
    let mut contents: Vec<u8> = Vec::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let mut got = 0usize;
        let status = read(
            vtable.state,
            handle,
            buffer.as_mut_ptr(),
            buffer.len(),
            0,
            &mut got,
            &mut errno,
        );
        if status != CapStatus::Ok {
            let _ = close(vtable.state, handle, &mut errno);
            return Err(format!("读 {} 失败（状态 {status:?}，errno {errno}）", path.display()));
        }
        if got == 0 {
            break;
        }
        contents.extend_from_slice(&buffer[..got]);
    }
    let _ = close(vtable.state, handle, &mut errno);
    String::from_utf8(contents).map_err(|_| format!("{} 不是 UTF-8", path.display()))
}

/// 用法提示（宿主侧）。
/// **脚本 `__file__` 的绝对路径**（第 407 轮，task-14 ✓）：cwd ＋ 词法消去 `.`／`..`，
/// **不解析符号链接**（与参照 `os.path.abspath` 同口径 ✓；`std::path::absolute` 会把 `..`
/// 留着 ✗ ⇒ 这里自己做一遍 ✓）。
fn absolute_script_path(path: &std::path::Path) -> std::path::PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut normalized = std::path::PathBuf::new();
    for component in joined.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// **`pyawa check [--format=json] <文件…>`**（PLAN §10.1；LSP 线①）：**只编译不执行**。
///
/// 范围：批量文件；批量诊断（不遇首错即止）；`.py` 只出语法类（`TS-26`／`MS-19`）、
/// `.pyawa` 出语法＋类型；`--format=json` 供 LSP ② 当数据源；退出码 **0＝无诊断／1＝有诊断／
/// 2＝用法或内部错误**。禁区：不对 `.py` 做类型诊断、不执行任何代码、不做 autofix、不实现 LSP 协议。
fn run_check(mut arguments: impl Iterator<Item = std::ffi::OsString>) -> i32 {
    let mut json = false;
    let mut files: Vec<std::ffi::OsString> = Vec::new();
    let mut end_of_flags = false;
    while let Some(argument) = arguments.next() {
        if !end_of_flags {
            if argument == std::ffi::OsStr::new("--") {
                end_of_flags = true;
                continue;
            }
            let text = argument.to_string_lossy();
            if let Some(value) = text.strip_prefix("--format=") {
                match value {
                    "json" => json = true,
                    "text" => json = false,
                    _ => {
                        usage(&format!("check 的 --format 只接受 json／text（收到 {value}）"));
                        return EXIT_HOST;
                    }
                }
                continue;
            }
            if text == "--format" {
                let Some(value) = arguments.next() else {
                    usage("check 的 --format 缺值");
                    return EXIT_HOST;
                };
                match value.to_string_lossy().as_ref() {
                    "json" => json = true,
                    "text" => json = false,
                    other => {
                        usage(&format!("check 的 --format 只接受 json／text（收到 {other}）"));
                        return EXIT_HOST;
                    }
                }
                continue;
            }
            if text.starts_with('-') {
                usage(&format!("check 不认识的选项：{text}"));
                return EXIT_HOST;
            }
        }
        files.push(argument);
    }
    if files.is_empty() {
        usage("check 至少要给一个文件");
        return EXIT_HOST;
    }
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for file in files {
        let path = std::path::PathBuf::from(&file);
        let display = path.to_string_lossy().into_owned();
        let mode = match path.extension().and_then(|extension| extension.to_str()) {
            Some("pyawa") => Mode::Extension,
            Some("py") => Mode::PurePython,
            _ => {
                usage(&format!("check 只接 .py／.pyawa（收到 {display}）"));
                return EXIT_HOST;
            }
        };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("pyawa check: 读不到 {display}：{error}");
                return EXIT_HOST;
            }
        };
        let source = match String::from_utf8(bytes) {
            Ok(source) => source,
            Err(_) => {
                diagnostics.push(Diagnostic {
                    file: display,
                    line: 0,
                    col: 0,
                    code: "syntax".to_owned(),
                    severity: "error".to_owned(),
                    message: "源文件不是合法 UTF-8".to_owned(),
                });
                continue;
            }
        };
        diagnostics.extend(check_source(&source, &display, mode));
    }
    if json {
        println!("{}", diagnostics_to_json(&diagnostics));
    } else {
        for diagnostic in &diagnostics {
            println!(
                "{}:{}:{}: {}: {} [{}]",
                diagnostic.file,
                diagnostic.line,
                diagnostic.col,
                diagnostic.severity,
                diagnostic.message,
                diagnostic.code
            );
        }
    }
    if diagnostics.is_empty() {
        0
    } else {
        EXIT_SCRIPT
    }
}

/// 把诊断列表手写序列化成 JSON 数组（**不引序列化库**：`CX-27` 只许 workspace 内部依赖）。
///
/// 字段固定为 `file`／`line`／`col`／`code`／`severity`／`message`（PLAN §10.1 ③）。
fn diagnostics_to_json(diagnostics: &[Diagnostic]) -> String {
    let mut out = String::from("[");
    for (index, diagnostic) in diagnostics.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("{\"file\":");
        json_string(&mut out, &diagnostic.file);
        out.push_str(",\"line\":");
        out.push_str(&diagnostic.line.to_string());
        out.push_str(",\"col\":");
        out.push_str(&diagnostic.col.to_string());
        out.push_str(",\"code\":");
        json_string(&mut out, &diagnostic.code);
        out.push_str(",\"severity\":");
        json_string(&mut out, &diagnostic.severity);
        out.push_str(",\"message\":");
        json_string(&mut out, &diagnostic.message);
        out.push('}');
    }
    out.push(']');
    out
}

/// JSON 字符串转义（`"`／`\`／控制字符；非 ASCII 原样输出，LSP 侧是 UTF-8 ✓）。
fn json_string(out: &mut String, text: &str) {
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other if (other as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", other as u32));
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

fn usage(reason: &str) {
    eprintln!("pyawa: {reason}");
    eprintln!("用法：pyawa <文件.py|文件.pyawa> [参数…]");
    eprintln!("      pyawa check [--format=json] <文件…>   # 只编译不执行；0=无诊断 1=有诊断 2=用法/内部错误");
    eprintln!("范围：跑单文件／给退出码／报未捕获异常；**本版还不能 `print`**（`CM-26`：`print` 须走 `sys.stdout → _io → fs`）。");
}

} // mod host_cli

/// **wasm 不用 CLI**：宿主入口是 ABI 导出（`PLAN §12.21` E3）；空 `main` 只为让 workspace 的
/// wasm 构建通过。
#[cfg(target_family = "wasm")]
fn main() {}

/// Unix 与 Windows 跑同一份 CLI（provider 由 `Platform*` 别名选平台实现，`PLAN §12.23`）。
#[cfg(not(target_family = "wasm"))]
fn main() {
    host_cli::run();
}
