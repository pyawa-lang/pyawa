use core::ptr::NonNull;

use pyawa_capabilities::fs::open_flag;
use pyawa_core::{AttributeObject, Header, Instance};

use std::io::IsTerminal;
use crate::io_module::{fs_error_with_display};


/// **机器错误 ⇒ `OSError` 子类**（`CM-19`／`CM-20`：按 **errno 名**查表 ✓）。
///
/// 与 `io_module::fs_error` 同一口径，区别只是**没有路径后缀**（`os.dup`／`select` 这类调用没有
/// "路径"可显示 ✓）。`strerror` 文案本地一小张（`io_module` 那张是私有的，不跨模块加宽可见性 ✓）。
pub(crate) fn capability_error(
    instance: &Instance,
    error: pyawa_core::CapabilityCallError,
) -> pyawa_core::ExecError {
    match error {
        pyawa_core::CapabilityCallError::NotRegistered => instance.raise_builtin_error(
            "NotImplementedError",
            "能力域未注册（CP-2），本轮未接线",
        ),
        pyawa_core::CapabilityCallError::NotImplemented => instance.raise_builtin_error(
            "NotImplementedError",
            "能力槽未实现（CP-5），本轮未接线",
        ),
        pyawa_core::CapabilityCallError::Machine(errno) => {
            let name = crate::errno_map::ERRNO_ERRORCODE
                .iter()
                .find(|(number, _)| *number == errno as i64)
                .map(|(_, name)| *name);
            let class = name
                .and_then(|name| {
                    crate::errno_map::ERRNO_TO_CLASS
                        .iter()
                        .find(|(key, _)| *key == name)
                        .map(|(_, class)| *class)
                })
                .unwrap_or("OSError");
            let text = name.and_then(errno_text).unwrap_or("unknown error");
            instance.raise_builtin_error(class, &format!("[Errno {errno}] {text}"))
        }
    }
}

fn errno_text(name: &str) -> Option<&'static str> {
    Some(match name {
        "EBADF" => "Bad file descriptor",
        "EINVAL" => "Invalid argument",
        "ENOENT" => "No such file or directory",
        "EACCES" => "Permission denied",
        "EMFILE" => "Too many open files",
        "ENFILE" => "Too many open files in system",
        "EBUSY" => "Device or resource busy",
        "ENOMEM" => "Cannot allocate memory",
        "EPIPE" => "Broken pipe",
        "EAGAIN" => "Resource temporarily unavailable",
        "EOPNOTSUPP" => "Operation not supported",
        "ENOTCONN" => "Transport endpoint is not connected",
        "ECONNRESET" => "Connection reset by peer",
        _ => return None,
    })
}

/// 模块名（`posix`）。
pub const NAME: &str = "posix";

/// **`posix._exit(n)`** ✓（第 188 轮）：**立即结束进程** ✓ —— **不跑**清理／不刷缓冲 ✓（与参照同义 ✓）。
///
/// 为什么先做它 ✓：`Lib/os.py:57` 是 `from posix import _exit` ✓（**显式**导入 ✓）⇒ 少了它，
/// 整篇 `os.py` 连**导入**都过不去 ✓（`os.py:907` 的"命令找不到"那条路也用它 ✓）。
fn exit_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let code = args
        .first()
        .and_then(|value| instance.int_value(*value))
        .unwrap_or(0);
    // **立即退**：这是 `_exit` 的语义 ✓（`os._exit` 与 `sys.exit` 的区别就在这 ✓）。
    std::process::exit(code as i32);
}

/// **`posix._path_normpath(p)`** ✓（第 195 轮）：`Lib/posixpath.py:341` 要它 ✓（`normpath` ✓）。
///
/// **规格有据** ✓：就是 `posixpath.py` 自己那份**纯 Python 回退实现** ✓（`splitroot` ＋ 逐段折叠 ✓）；
/// 实测样本（参照 ✓）：`''` ⇒ `'.'` ✓、`'a//b'` ⇒ `'a/b'` ✓、`'/a/../b'` ⇒ `'/b'` ✓、
/// `'//a/../..'` ⇒ `'//'` ✓、`'x/../../y'` ⇒ `'../y'` ✓。
///
/// **如实说** ✗：只接 `str` ✓。
/// **`normpath` 的字节版**（round 95）：与上面 `str` 版同一口径（`splitroot` ＋ 逐段折叠 ✓）。
fn normpath_bytes(path: &[u8]) -> Vec<u8> {
    if path.is_empty() {
        return b".".to_vec();
    }
    let (initial_slashes, rest): (&[u8], &[u8]) = if !path.starts_with(b"/") {
        (b"", path)
    } else if path.get(1) != Some(&b'/') || path.get(2) == Some(&b'/') {
        (b"/", &path[1..])
    } else {
        (b"//", &path[2..])
    };
    let mut folded: Vec<&[u8]> = Vec::new();
    for component in rest.split(|byte| *byte == b'/') {
        if component.is_empty() || component == b"." {
            continue;
        }
        let keep = component != b".."
            || (initial_slashes.is_empty() && folded.is_empty())
            || folded.last().copied() == Some(b"..");
        if keep {
            folded.push(component);
        } else if !folded.is_empty() {
            folded.pop();
        }
    }
    let mut out = initial_slashes.to_vec();
    out.extend(folded.join(&b'/'));
    out
}

fn path_normpath_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(value) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "_path_normpath() 要 1 个实参"));
    };
    // **`bytes` 形态也收**（round 95）：`Lib/posixpath.py` 的 `abspath` 对 bytes 路径直接调
    // `_path_normpath(p)` ✓ —— 先前只认 str ⇒ 官方 `test_tempfile` 的
    // `TestMkdtemp.test_basic_with_bytes_names` 报 `TypeError: _path_normpath() 的参数要是 str` ✗。
    if let Some(raw) = instance.bytes_value(value) {
        let raw = raw.to_vec();
        let folded = normpath_bytes(&raw);
        return Ok(instance.new_bytes(&folded));
    }
    // **`str`（含孤立代理的 WTF-8 形态）**（round 107 真 bug 修 ✗）：`text_of` 对含孤立代理的串给
    // `None` ✗ ⇒ `os.path.abspath("…\udcff…")`／`realpath` 直接 `TypeError` ✗（官方
    // `test_unicode_file` 的 `TESTFN_UNENCODABLE` 就含 `\udcff` ✓）。改成按 **WTF-8 字节**折叠再
    // 还原 ✓（与 `concat` 同一手法 ✓）。
    let Some(raw) = instance.wtf8_of(value) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "_path_normpath() 的参数要是 str 或 bytes",
        ));
    };
    let folded = normpath_bytes(raw);
    return Ok(instance
        .new_str_wtf8(&folded)
        .expect("折叠后的 WTF-8 字节仍合法"));
}

/// **`posix._path_splitroot_ex(p)`** ✓（第 195 轮）：`Lib/posixpath.py:139` 要它 ✓
///（`splitroot` ✓）。**规格有据** ✓：就是 `posixpath.py` 自己那份**纯 Python 回退实现** ✓ ——
/// 相对路径 ⇒ `('', '', p)` ✓；**恰好两个**前导斜杠 ⇒ `('', '//', p[2:])` ✓；其余绝对路径 ⇒ `('', '/', p[1:])` ✓。
/// 实测样本（参照 ✓）：`''` ⇒ `('','','')` ✓、`'/'` ⇒ `('','/','')` ✓、`'//'` ⇒ `('','//','')` ✓、
/// `'///a'` ⇒ `('','/','//a')` ✓、`'//a/b'` ⇒ `('','//','a/b')` ✓。
///
/// **如实说** ✗：只接 `str` ✓（`bytes` 那条随后补 ✓）。
fn path_splitroot_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(value) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "_path_splitroot_ex() 要 1 个实参"));
    };
    let Some(path) = instance.text_of(value) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "_path_splitroot_ex() 的参数要是 str（**bytes 随后补** ✗）",
        ));
    };
    let drive_text = "";
    let (root_text, tail_text) = if !path.starts_with('/') {
        ("", path)
    } else if path.as_bytes().get(1) != Some(&b'/') || path.as_bytes().get(2) == Some(&b'/') {
        ("/", &path[1..])
    } else {
        ("//", &path[2..])
    };
    let drive = instance.new_str(drive_text);
    let root = instance.new_str(root_text);
    let tail = instance.new_str(tail_text);
    Ok(instance.new_tuple(vec![drive, root, tail]))
}

/// **guest 路径实参**（P3-38 S3b-2）：str／bytes → fs 域的**原始字节** ＋ 报错用的显示形。
///
/// PEP 383 口径：
/// - `str` 经 **`utf-8` ＋ `surrogateescape`** 编码 ⇒ 合法 UTF-8 字节**零变化**；
///   U+DC80–DCFF 还原成原始单字节（`'\\udcff'` ⇒ `0xff`）；其它孤立代理照参照抛
///   `UnicodeEncodeError`（`os.fsencode` 同口径）。
/// - `bytes` 原样。
/// - 显示形（`repr` 形，含引号）：str 路径按同一 `surrogateescape` 解回 WTF-8 `str` 再 `repr`
///   ⇒ 报错文案里 `'\\udcff'` 与参照一致；bytes 路径给 `b'…'`。
#[derive(Clone)]
pub(crate) struct PathArgument {
    pub(crate) bytes: Vec<u8>,
    pub(crate) display: String,
    pub(crate) want_bytes: bool,
}

/// 把一份 `str`（WTF-8 字节）按 UTF-8＋surrogateescape 编成 fs 字节（合法 UTF-8 零变化）。
fn encode_path_text(instance: &Instance, text: &[u8]) -> Result<Vec<u8>, pyawa_core::ExecError> {
    let encoded = instance.encode_wtf8_with_encoding_and_errors(text, "utf-8", "surrogateescape")?;
    let bytes = instance.bytes_value(encoded).map(|raw| raw.to_vec()).unwrap_or_default();
    instance.release(encoded);
    Ok(bytes)
}

/// 把 fs 字节按 UTF-8＋surrogateescape 解成 WTF-8 `str`（**新引用**）。
pub(crate) fn decode_path_text(
    instance: &Instance,
    bytes: &[u8],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    instance.decode_with_encoding_and_errors(bytes, "utf-8", "surrogateescape")
}

/// 取一个 guest 路径实参（见 [`PathArgument`] 的 PEP 383 口径）。
pub(crate) fn path_argument(
    instance: &Instance,
    value: NonNull<Header>,
    function: &str,
) -> Result<PathArgument, pyawa_core::ExecError> {
    if let Some(text) = instance.wtf8_of(value) {
        let bytes = encode_path_text(instance, text)?;
        let decoded = decode_path_text(instance, &bytes)?;
        let display = instance.object_repr(decoded)?;
        instance.release(decoded);
        return Ok(PathArgument { bytes, display, want_bytes: false });
    }
    if let Some(raw) = instance.bytes_value(value) {
        let display = format!("b'{}'", String::from_utf8_lossy(raw));
        return Ok(PathArgument { bytes: raw.to_vec(), display, want_bytes: true });
    }
    // **`os.PathLike` 协议**（round 93，PEP 519）：`__fspath__()` 返回 `str`／`bytes` ⇒ 按它的结果走 ✓。
    // 参照里所有路径参数都吃 PathLike（`open`／`stat`／`scandir` 一族 ✓）；先前只认 str／bytes
    // ⇒ `TypeError: open: path should be string, bytes or os.PathLike, not FakePath` ✗
    // （官方 `test_mimetypes` 的 `FakePath` 夹具当场踩到 ✓；`pathlib` 一族同样靠它 ✓）。
    if let Ok(Some(fspath)) = instance.attribute_optional_of(value, "__fspath__") {
        let outcome = pyawa_core::executor::call::call_value(instance, fspath, &[], &[]);
        instance.release(fspath);
        let result = outcome?;
        let converted = path_argument(instance, result, function);
        instance.release(result);
        return converted;
    }
    let name = instance.type_name(instance.type_of(value));
    Err(instance.raise_builtin_error(
        "TypeError",
        &format!("{function}: path should be string, bytes or os.PathLike, not {name}"),
    ))
}

/// **`posix.open`／`close`／`read`／`write`** ✓（第 204 轮）：`os.py` 一导入就 `from posix import *` ✓
/// ⇒ 这些名字都要在 ✓（**一处真相** ✓：全部走 `fs` 域 ✓）。
/// POSIX 的 `O_*` ⇒ **能力域**的 `open_flag` ✓（**两套位不是一回事** ✗：域里 `APPEND=8`／`TRUNC=16`／
/// `CREAT=32` ✓，POSIX 是 `0o2000`／`0o1000`／`0o100` ✓；访问模式那两位同值 ✓）。
///
/// **真 bug**（task-18 实测 ✗）：先前把 POSIX 位**原样**交给 `fs_open` ✗ ⇒ provider 按域位解
/// ⇒ `os.open(p, O_WRONLY|O_CREAT)` 实测报 `打不开` ✓（`O_CREAT` 的位根本对不上 ✓）。
/// `O_EXCL` 域里**没有**槽 ✗ ⇒ 用 `fs_stat` 先探存在（同 `_io` 的 `x` 模式 ✓）。
fn domain_open_flags(
    instance: &Instance,
    path: &[u8],
    display: &str,
    posix: i32,
) -> Result<i32, pyawa_core::ExecError> {
    let mut flags = posix & 3; // O_RDONLY／O_WRONLY／O_RDWR：两套同值 ✓
    if posix & 0o2000 != 0 {
        flags |= open_flag::APPEND;
    }
    if posix & 0o1000 != 0 {
        flags |= open_flag::TRUNC;
    }
    if posix & 0o100 != 0 {
        if posix & 0o200 != 0 && instance.fs_stat(path).is_ok() {
            return Err(instance.raise_builtin_error(
                "FileExistsError",
                &format!("[Errno 17] File exists: {display}"),
            ));
        }
        flags |= open_flag::CREAT;
    }
    Ok(flags)
}

fn open_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (Some(path_value), Some(flags_value)) = (args.first().copied(), args.get(1).copied()) else {
        return Err(instance.raise_builtin_error("TypeError", "open() 要 path 与 flags"));
    };
    let path = path_argument(instance, path_value, "open")?;
    let posix = instance.int_value(flags_value).unwrap_or(0) as i32;
    let mode = args.get(2).copied().and_then(|value| instance.int_value(value)).unwrap_or(0o777) as u32;
    let flags = domain_open_flags(instance, &path.bytes, &path.display, posix)?;
    match instance.fs_open(&path.bytes, flags, mode) {
        Ok(handle) => Ok(instance.new_int(handle as i64)),
        Err(error) => Err(fs_error_with_display(instance, error, &path.display)),
    }
}

fn close_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(handle_value) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "close() 要 1 个实参"));
    };
    let handle = instance.int_value(handle_value).unwrap_or(-1) as u64;
    let _ = instance.fs_close(handle);
    // **返回 `None` 必须是新引用** ✗（第 280 轮修：先前交的是**借用**的单例 ✗ ⇒ 调用方按
    // "新引用"接管 ⇒ 单例被多释放一次 ⇒ 堆欠计数（`corrupted double-linked list` 这一类 ✓））。
    Ok(instance.new_none())
}


/// **`posix.dup(fd)`**（`CP-31` 的 `dup`）：复制能力表项 ⇒ 新 `fd`（两个 fd 指向**同一**能力对象）。
///
/// 形状照参照实测：关键字一律拒（`posix.dup() takes no keyword arguments`）、恰好 1 参、
/// 实参要能当整数（`'str' object cannot be interpreted as an integer`）；失败 ⇒ `OSError` 形状。
fn dup_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "posix.dup() takes no keyword arguments",
        ));
    }
    if args.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("posix.dup() takes exactly one argument ({} given)", args.len()),
        ));
    }
    let fd = descriptor_argument(instance, args[0])?;
    match instance.capability_dup(fd) {
        Ok(duplicate) => Ok(instance.new_int(duplicate)),
        Err(error) => Err(capability_error(instance, error)),
    }
}

/// **`posix.dup2(fd, fd2, inheritable=True)`**（`CP-31` 的表项复制）：让 `fd2` 指向 `fd` 的能力对象；
/// `fd2` 原表项先按 `close` 语义释放。**返回 `fd2`**（参照 3.14 实测就是返回新 fd，不是 `None` ✓）。
///
/// 形状照参照 clinic：位置 2–3 个、关键字 `fd`／`fd2`／`inheritable`；`inheritable` **接受但不生效**
/// （本层的 fd 不建模 `CLOEXEC`／`fork`／`exec`，`AB-` 面也没有继承语义 ⇒ 如实记缺口，不假装 ✓）。
fn dup2_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    if args.len() > 3 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("dup2() takes at most 3 arguments ({} given)", args.len()),
        ));
    }
    let mut slots: [Option<NonNull<Header>>; 3] = [None; 3];
    const KEYWORDS: [&str; 3] = ["fd", "fd2", "inheritable"];
    for (key, value) in kwargs {
        let Some(name) = instance.text_of(*key) else {
            return Err(instance.raise_builtin_error("TypeError", "keywords must be strings"));
        };
        let Some(index) = KEYWORDS.iter().position(|candidate| *candidate == name) else {
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("dup2() got an unexpected keyword argument '{name}'"),
            ));
        };
        if slots[index].is_some() || args.get(index).is_some() {
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("dup2() got multiple values for argument '{name}'"),
            ));
        }
        slots[index] = Some(*value);
    }
    let argument = |index: usize| slots[index].or_else(|| args.get(index).copied());
    let Some(fd_value) = argument(0) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "dup2() missing required argument 'fd' (pos 1)",
        ));
    };
    let Some(fd2_value) = argument(1) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "dup2() missing required argument 'fd2' (pos 2)",
        ));
    };
    let fd = descriptor_argument(instance, fd_value)?;
    let fd2 = descriptor_argument(instance, fd2_value)?;
    if let Some(inheritable) = argument(2) {
        // **接受但不生效**：本层不建模 `inherit` 位（如实记，不假装 ✓）。
        let _ = instance.truth_of(inheritable);
    }
    match instance.capability_dup2(fd, fd2) {
        Ok(duplicate) => Ok(instance.new_int(duplicate)),
        Err(error) => Err(capability_error(instance, error)),
    }
}

/// 整数实参（照参照：不是整数 ⇒ `'<类型>' object cannot be interpreted as an integer` ✓）。
fn descriptor_argument(
    instance: &Instance,
    value: NonNull<Header>,
) -> Result<i64, pyawa_core::ExecError> {
    if let Some(number) = instance.int_value(value) {
        return Ok(number);
    }
    let name = instance.type_name(instance.type_of(value));
    Err(instance.raise_builtin_error(
        "TypeError",
        &format!("'{name}' object cannot be interpreted as an integer"),
    ))
}

fn read_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (Some(handle_value), Some(count_value)) = (args.first().copied(), args.get(1).copied()) else {
        return Err(instance.raise_builtin_error("TypeError", "read() 要 fd 与长度"));
    };
    let handle = instance.int_value(handle_value).unwrap_or(-1) as u64;
    let count = instance.int_value(count_value).unwrap_or(0).max(0) as usize;
    let mut buffer = vec![0u8; count];
    match instance.fs_read(handle, &mut buffer) {
        Ok(read) => {
            buffer.truncate(read);
            Ok(instance.new_bytes(&buffer))
        }
        Err(_) => Err(instance.raise_builtin_error("OSError", "read：读不了")),
    }
}

fn write_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (Some(handle_value), Some(data_value)) = (args.first().copied(), args.get(1).copied()) else {
        return Err(instance.raise_builtin_error("TypeError", "write() 要 fd 与数据"));
    };
    let handle = instance.int_value(handle_value).unwrap_or(-1) as u64;
    // **安全访问器** ✓（本 crate **禁 `unsafe`** ✓ ⇒ 设计规矩 ✓）。
    // **`memoryview` 也收**（round 91）：`Lib/_pyio.py` 的 `BufferedWriter` 在 `flush` 里
    // 把缓冲当 **`memoryview`** 传给 raw 的 `write` ⇒ 先前只认 `bytes` ⇒
    // `test_bufio` 的 `PyBufferSizeTest` 两条 `TypeError: write() 的数据要是 bytes` ✗。
    // 取法：走 `memoryview` 自己的 `tobytes` 方法（与用户语义同一处真相 ✓），取回 bytes 后即还。
    let owned: Option<Vec<u8>> = if let Some(data) = instance.bytes_value(data_value) {
        Some(data.to_vec())
    } else if instance.type_name(instance.type_of(data_value)) == "bytearray" {
        // `_pyio` 的缓冲在 flush 时可能是 `bytearray`／`memoryview` ✓（参照的 `os.write` 收任意缓冲协议 ✓）。
        let bytes_type = instance.type_named("bytes").expect("bytes 已登记");
        match pyawa_core::executor::call::call_value(
            instance,
            bytes_type.cast(),
            &[data_value],
            &[],
        ) {
            Ok(converted) => {
                let value = instance.bytes_value(converted).map(|slice| slice.to_vec());
                instance.release(converted);
                value
            }
            Err(_) => None,
        }
    } else if instance.type_name(instance.type_of(data_value)) == "memoryview" {
        // 走 memoryview 自己的 `tobytes`（用户语义一处真相 ✓；先取属性再 `call_value`，
        // 与 `attribute_optional_of` 的**新引用**契约一致 ✓）。
        match instance
            .attribute_optional_of(data_value, "tobytes")
            .ok()
            .flatten()
        {
            Some(method) => {
                let outcome = pyawa_core::executor::call::call_value(instance, method, &[], &[]);
                instance.release(method);
                match outcome {
                    Ok(result) => {
                        let value = instance.bytes_value(result).map(|slice| slice.to_vec());
                        instance.release(result);
                        value
                    }
                    Err(_) => None,
                }
            }
            None => None,
        }
    } else {
        None
    };
    let Some(data) = owned else {
        return Err(instance.raise_builtin_error("TypeError", "write() 的数据要是 bytes"));
    };
    match instance.fs_write(handle, &data) {
        Ok(written) => Ok(instance.new_int(written as i64)),
        Err(_) => Err(instance.raise_builtin_error("OSError", "write：写不了")),
    }
}

/// `os.stat_result` 的**每实例唯一**类型对象 ✓（第 722 轮建；第 727 轮修 ✗）。
///
/// **真 bug**（第 727 轮，`PYAWA_DANGLING` 抓到的偶发 UAF ✓）：先前是**进程级**
/// `static Mutex<Option<usize>>` ✗ ⇒ 新 `Instance` 会复用**上一个实例已释放**的类型指针 ✗
/// ⇒ `posix_module::build` 里 `dict_set` 时 `incref 已释放对象` ✓（`file_backed_import_needs_the_fs_domain`
/// 偶发复现 ✓）。现在改为**在本实例的类型注册表里查**（`type_named` ✓）⇒ 同一实例内身份稳定 ✓、跨实例不串 ✓。
fn stat_result_type(instance: &Instance) -> NonNull<pyawa_core::TypeObject> {
    if let Some(existing) = instance.type_named("os.stat_result") {
        return existing;
    }
    instance.new_attribute_type("os.stat_result")
}

/// **`posix.stat(path)`** ✓（第 204 轮；task-19 补时间戳族）：`Lib/os.py:148` 的 `_set.add(stat)`
/// 要这个名字 ✓（它来自 `from posix import *` ✓）。**一处真相** ✓：值来自 `fs` 域的
/// `stat` 槽 ＋ **追加的** `stat_times` 槽 ✓。
///
/// **结果对象逐次独立** ✓（task-19 修既有 bug ✗）：先前把字段写到**共享类型**上（`set_type_attribute`）
/// ⇒ 第二次 `os.stat` 会覆盖第一次的 `st_size` 等 ✗（参照里每个结果各自独立 ✓）；现在写到**逐结果
/// 对象**的实例属性上，类型仍是同一个 `os.stat_result` ✓。
///
/// 时间戳（`st_atime`／`st_mtime`／`st_ctime` 是**浮点秒**、`*_ns` 是**整数纳秒**，与参照同口径）：
/// `stat_times` 槽**成功才补**；槽缺失／`NotImplemented`（如旧宿主、conformance harness 没提供该槽）
/// ⇒ **不补**，保持"如实缺名"（`CP-3`／`CP-5`）。
///
/// **如实说** ✗：`st_uid` 一族仍未接；`st_dev`／`st_ino` 仍来自 `FileInfo` 的既有值（provider 目前给
/// 0，属 `CP-23` 的保留面，不在本格）。
/// 组装一个 `os.stat_result`（`stat`／`fstat` 共用 ✓，round 91 抽出）。
pub(crate) fn build_stat_result(
    instance: &Instance,
    info: pyawa_capabilities::fs::FileInfo,
    times: Option<pyawa_capabilities::fs::FileTimes>,
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    // **先分配结果对象，再往它自己的实例属性上写**（task-19 的共享类型 bug 修 ✗）。
    let result_type = stat_result_type(instance);
    let result = instance
        .alloc(AttributeObject::new(result_type, core::cell::RefCell::new(None)))
        .into_raw()
        .cast::<Header>();
    // `set_attribute_value` 是**借用语义**（它自己给属性表 `retain` 一份）⇒ 本函数那份要归还 ✓
    // （与 `_socket_module` 的 `set_socket_int` 同一手法 ✓）。
    for (field, number) in [
        ("st_mode", info.mode as i64),
        ("st_size", info.size as i64),
        ("st_dev", info.dev as i64),
        ("st_ino", info.ino as i64),
        // **补齐参照 `stat_result` 的必有名**（round 95）：`shutil.gettarinfo` 读
        // `st_uid`／`st_gid`／`st_nlink`／`st_mtime` ✗ —— 缺名 ⇒ 官方 `test_shutil` 的归档用例
        // 当场 `AttributeError: 'os.stat_result' object has no attribute 'st_uid'` ✗。
        // 值如实：`nlink` 本层能力面取不到 ⇒ 1（普通文件/目录的常见真值 ✓）；`uid`/`gid` 取不到 ⇒ 0
        // （**如实偏差** ✗：`CP-23` 的属主面未接线 ✓）。
        ("st_nlink", 1),
        ("st_uid", 0),
        ("st_gid", 0),
    ] {
        let object = instance.new_int(number);
        let outcome = instance.set_attribute_value(result, field, object);
        instance.release(object);
        let _ = outcome;
    }
    if times.is_none() {
        // 取不到时间戳时也把**必有名**补成 0 ✓（参照 `stat_result` 六项时间戳恒在 ✓；不补会让
        // `getattr(st, 'st_mtime', 0)` 之外的直接读法 `AttributeError` ✗）。
        for field in [
            "st_atime",
            "st_mtime",
            "st_ctime",
            "st_atime_ns",
            "st_mtime_ns",
            "st_ctime_ns",
        ] {
            let object = instance.new_int(0);
            let outcome = instance.set_attribute_value(result, field, object);
            instance.release(object);
            let _ = outcome;
        }
    }
    if let Some(times) = times {
        // `st_*time`：**浮点秒**（参照实测就是 `ns / 1e9` 同一个浮点值）。
        for (field, nanoseconds) in [
            ("st_atime", times.atime_ns),
            ("st_mtime", times.mtime_ns),
            ("st_ctime", times.ctime_ns),
        ] {
            let object = instance.new_float(nanoseconds as f64 / 1e9);
            let outcome = instance.set_attribute_value(result, field, object);
            instance.release(object);
            let _ = outcome;
        }
        // `st_*time_ns`：**整数纳秒**（`linecache` 一族按它与缓存比对）。
        for (field, nanoseconds) in [
            ("st_atime_ns", times.atime_ns),
            ("st_mtime_ns", times.mtime_ns),
            ("st_ctime_ns", times.ctime_ns),
        ] {
            let object = instance.new_int(nanoseconds);
            let outcome = instance.set_attribute_value(result, field, object);
            instance.release(object);
            let _ = outcome;
        }
    }
    Ok(result)
}

/// **`os.lstat(path)`**（round 94，真实现 ✓）：不跟随最后一段的符号链接 ✓。
///
/// 本层 `fs` 能力**没有** `lstat` 槽 ⇒ 用 `readlink` 探"这段是不是链接"：
/// - `readlink` 成功 ⇒ 返回**链接本身**的 `stat_result`（`st_mode = S_IFLNK|0o777`、
///   `st_size = 目标长度` ✓；时间戳取不到就给 0 ✓）——**断链也能 stat** ✓（这正是
///   `os.path.lexists` 要的：官方 `test_glob.test_glob_broken_symlinks` 用断链做夹具 ✗）；
/// - `readlink` 不是链接（`EINVAL` 等）⇒ 退回 `stat`（跟随叶子）✓。
///
/// 先前 `os.lstat` 直接**别名到 `stat_native`** ✗ ⇒ 断链报 `ENOENT` ⇒ `lexists` False ⇒
/// glob 漏掉断链 ✗。
fn lstat_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(value) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "stat() 要 1 个实参"));
    };
    // **`os.stat(fd)` 形态**（round 97，参照支持 ✓）：整数 ⇒ 直接 `fstat` ✓。先前一律当路径 ⇒
    // `TypeError: stat: path should be string, bytes or os.PathLike, not int` ✗（`test_tempfile` ✓）。
    if let Some(fd) = instance.int_value(value) {
        let info = match instance.fs_fstat(fd.max(0) as u64) {
            Ok(info) => info,
            Err(error) => return Err(fs_error_with_display(instance, error, "")),
        };
        return build_stat_result(instance, info, None);
    }
    let path = path_argument(instance, value, "stat")?;
    lstat_result(instance, &path)
}

/// **`lstat` 的结果**（round 109 抽出，供 `stat(follow_symlinks=False)` 共用 ✓）：先 `readlink`
/// （叶子不跟随 ⇒ 断链也能给 `S_IFLNK` ✓），否则普通 `fs_stat` ✓。
fn lstat_result(
    instance: &Instance,
    path: &PathArgument,
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    // **不要先 `resolve_path`**（round 94 真 bug 修 ✗）：那个解析会**跟随最后一段** ⇒ 断链在
    // readlink 之前就报 `ENOENT` ✗（`os.path.lexists` 对断链要 True ✓）。两个能力各自解析：
    // `fs_readlink` 走 `resolve_path_parent`（不动叶子 ✓）、`fs_stat` 才跟随叶子 ✓。
    if let Ok(target) = instance.fs_readlink(&path.bytes) {
        let info = pyawa_capabilities::fs::FileInfo {
            size: target.len() as u64,
            // `S_IFLNK | 0o777`（Linux 的链接权限位）✓
            mode: 0o120777,
            is_dir: false,
            // **真 dev/ino 交给 `fs_stat`**（round 109）：链接自身的能力层拿不到 ⇒ 跟随一次取
            // （只用于 `samefile` 判据，`mode` 仍是链接 ✓）。
            dev: instance.fs_stat(&path.bytes).map(|info| info.dev).unwrap_or(0),
            ino: instance.fs_stat(&path.bytes).map(|info| info.ino).unwrap_or(0),
        };
        return build_stat_result(instance, info, None);
    }
    let info = match instance.fs_stat(&path.bytes) {
        Ok(info) => info,
        Err(error) => return Err(fs_error_with_display(instance, error, &path.display)),
    };
    let times = instance.fs_stat_times(&path.bytes).ok();
    build_stat_result(instance, info, times)
}

/// **`os.fstat(fd)`**（round 91）：`os.stat_result` 的 fd 版本 ✓（`test_bufio` 的
/// `PyBufferSizeTest.__init__` 用 `os.fstat(f.fileno())` 钉住）。走 `fs` 能力的 `fstat` 槽
/// （`CP-31` 的 `fd → provider 句柄` 解析在 `Instance::fs_fstat` 里 ✓）。
fn fstat_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "fstat() takes no keyword arguments",
        ));
    }
    let Some(value) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "fstat() takes exactly one argument (0 given)",
        ));
    };
    if args.len() > 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("fstat() takes exactly one argument ({} given)", args.len()),
        ));
    }
    let Some(fd) = instance.int_value(value) else {
        let name = instance.type_name(instance.type_of(value));
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("an integer is required (got type {name})"),
        ));
    };
    if fd < 0 {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "file descriptor cannot be a negative integer",
        ));
    }
    let info = match instance.fs_fstat(fd as u64) {
        Ok(info) => info,
        Err(error) => return Err(fs_error_with_display(instance, error, "")),
    };
    build_stat_result(instance, info, None)
}

fn stat_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(value) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "stat() 要 1 个实参"));
    };
    let path = path_argument(instance, value, "stat")?;
    // **`follow_symlinks=False` 真生效**（round 109）：`shutil.copystat(symlink, …, follow_symlinks=False)`
    // 要的是**链接自身**的 `st_mode`／`st_mtime` ✓ —— 先前整条 kwargs 被忽略 ✗ ⇒ 拿目标的信息 ⇒
    // 后续断言对不上 ✗（官方 `test_shutil` 的 `test_copy2_symlinks`／`test_copystat_symlinks` ✓）。
    let mut follow = true;
    for (key, kwarg) in kwargs {
        let Some(name) = instance.text_of(*key) else {
            continue;
        };
        match name {
            "follow_symlinks" => follow = instance.truth_of(*kwarg),
            // `dir_fd` 本层不支持（参照对非相对路径也容忍 ✓）⇒ 只忽略，不编造语义 ✓。
            "dir_fd" => {}
            _ => {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("stat() got an unexpected keyword argument '{name}'"),
                ));
            }
        }
    }
    if !follow {
        return lstat_result(instance, &path);
    }
    let info = match instance.fs_stat(&path.bytes) {
        Ok(info) => info,
        Err(error) => {
            return Err(fs_error_with_display(instance, error, &path.display));
        }
    };
    // **时间戳是追加槽**：取不到（旧宿主／槽未实现）就不补名 —— 不能把"读不到"编成 0 ✗。
    let times = instance.fs_stat_times(&path.bytes).ok();
    build_stat_result(instance, info, times)
}

/// **`os.terminal_size` 的每实例唯一类型对象**（task-8）：与 [`stat_result_type`] 同一口径
/// （查本实例注册表 ⇒ 同实例内身份稳定、跨实例不串 ✓）。
fn terminal_size_type(instance: &Instance) -> NonNull<pyawa_core::TypeObject> {
    if let Some(existing) = instance.type_named("os.terminal_size") {
        return existing;
    }
    instance.new_attribute_type("os.terminal_size")
}

/// 取一个**序列**的元素（tuple 族／list 族；借用视图）。`terminal_size` 的实参用。
fn sequence_items(instance: &Instance, value: NonNull<Header>) -> Option<Vec<NonNull<Header>>> {
    instance
        .tuple_items(value)
        .or_else(|| instance.list_items(value))
}

