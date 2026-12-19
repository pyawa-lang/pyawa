// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 实例字典里的整数状态 ✓。
pub(crate) fn file_int(instance: &Instance, this: NonNull<Header>, name: &str) -> i64 {
    attr_of(instance, this, name)
        .and_then(|value| instance.int_of(value))
        .and_then(|value| value.to_i64())
        .unwrap_or(0)
}

/// 实例字典里的布尔状态 ✓。
pub(crate) fn file_flag(instance: &Instance, this: NonNull<Header>, name: &str) -> bool {
    attr_of(instance, this, name)
        .map(|value| instance.truth_of(value))
        .unwrap_or(false)
}

/// 实例字典里的**文本**状态 ✓（`_data` 在文本模式是 `str` ✓）。
pub(crate) fn file_text(instance: &Instance, this: NonNull<Header>, name: &str) -> Option<String> {
    attr_of(instance, this, name).and_then(|value| instance.text_of(value)).map(|text| text.to_owned())
}

/// 实例字典里的**字节**状态 ✓（`_data` 在二进制模式是 `bytes` ✓）。
pub(crate) fn file_bytes(instance: &Instance, this: NonNull<Header>, name: &str) -> Vec<u8> {
    attr_of(instance, this, name)
        .and_then(|value| instance.bytes_value(value).map(|raw| raw.to_vec()))
        .unwrap_or_default()
}

/// 把当前缓冲区**整段落盘** ✓（写模式 ✓；`append` ⇒ 靠 `O_APPEND` ✓，其余先 `seek(0)` ✓）。
pub(crate) fn file_flush_data(instance: &Instance, this: NonNull<Header>) -> Result<(), ExecError> {
    if !file_flag(instance, this, "_writable") || !file_flag(instance, this, "_dirty") {
        return Ok(());
    }
    let handle = file_int(instance, this, "_handle");
    if handle < 0 {
        return Ok(());
    }
    let handle = handle as u64;
    let bytes = if file_flag(instance, this, "_binary") {
        file_bytes(instance, this, "_data")
    } else {
        let text = file_text(instance, this, "_data").unwrap_or_default();
        let encoding = file_text(instance, this, "_encoding").unwrap_or_else(|| "utf-8".to_owned());
        let encoded = instance.encode_with_encoding(&text, &encoding)?;
        let raw = instance.bytes_value(encoded).map(|value| value.to_vec()).unwrap_or_default();
        instance.release(encoded);
        raw
    };
    if !file_flag(instance, this, "_append") {
        instance.fs_seek(handle, 0, 0).map_err(|error| fs_error(instance, error, ""))?;
    }
    write_all(instance, handle, &bytes).map_err(|error| fs_error(instance, error, ""))?;
    let clean = instance.new_bool(false);
    set_attr(instance, this, "_dirty", clean);
    Ok(())
}

/// 读满一个句柄 ✓（读模式在 `open()` 时用 ✓）。
pub(crate) fn read_all(instance: &Instance, handle: u64) -> Result<Vec<u8>, pyawa_core::CapabilityCallError> {
    let mut out = Vec::new();
    loop {
        let mut chunk = vec![0u8; 65536];
        let read = instance.fs_read(handle, &mut chunk)?;
        if read == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..read.min(chunk.len())]);
    }
    Ok(out)
}

/// 写满一个句柄 ✓（`fs_write` 可能短写 ✓）。
pub(crate) fn write_all(
    instance: &Instance,
    handle: u64,
    bytes: &[u8],
) -> Result<(), pyawa_core::CapabilityCallError> {
    let mut offset = 0usize;
    while offset < bytes.len() {
        let written = instance.fs_write(handle, &bytes[offset..])?;
        if written == 0 {
            break;
        }
        offset += written.min(bytes.len() - offset);
    }
    Ok(())
}

/// `errno` 名字 ⇒ 参照的 `strerror` 文案 ✓（**先覆盖常见几档** ✗，表外落 `OSError` ✓）。
pub(crate) fn strerror(name: &str) -> Option<&'static str> {
    Some(match name {
        "ENOENT" => "No such file or directory",
        "EACCES" => "Permission denied",
        "EISDIR" => "Is a directory",
        "EEXIST" => "File exists",
        "ENOTDIR" => "Not a directory",
        "EPERM" => "Operation not permitted",
        // **`readlink`／`realpath` 一族要的**（task-10 ✓；文案照参照 `strerror(3)` 本机实测 ✓）：
        // 非符号链接 ⇒ `EINVAL` ✓、符号链接环 ⇒ `ELOOP` ✓、路径过长 ⇒ `ENAMETOOLONG` ✓。
        "EINVAL" => "Invalid argument",
        "ELOOP" => "Too many levels of symbolic links",
        "ENAMETOOLONG" => "File name too long",
        // **round 268：`pathlib` 一族的日常 errno 文案**（glibc `strerror` 实测口径 ✓）——
        // 先前 `rmdir` 非空目录报 `[Errno 39] unknown error` ✗（参照 `Directory not empty`）。
        "ENOTEMPTY" => "Directory not empty",
        "EBUSY" => "Device or resource busy",
        "EXDEV" => "Invalid cross-device link",
        "ENOSPC" => "No space left on device",
        "EROFS" => "Read-only file system",
        "EMFILE" => "Too many open files",
        "ENFILE" => "Too many open files in system",
        "EAGAIN" => "Resource temporarily unavailable",
        "EINTR" => "Interrupted system call",
        "EIO" => "Input/output error",
        "EBADF" => "Bad file descriptor",
        "ENOMEM" => "Cannot allocate memory",
        "EFAULT" => "Bad address",
        "ENOSYS" => "Function not implemented",
        "EOPNOTSUPP" => "Operation not supported",
        "EADDRINUSE" => "Address already in use",
        "ECONNREFUSED" => "Connection refused",
        "ETIMEDOUT" => "Connection timed out",
        "EPIPE" => "Broken pipe",
        "EOVERFLOW" => "Value too large for defined data type",
        _ => return None,
    })
}

/// 能力域错误 ⇒ 参照口径的 `OSError` 子类 ✓（`CM-19`／`CM-20`：按 **errno 名**查表 ✓）。
///
/// `display` 是**路径的裸文本** ✓（本函数按参照 `OSError` 文案给它套一层单引号 ✓ —— `str` 路径的
/// 形态）。**已经是引号形态的**（`bytes` 路径 ⇒ `b'…'`）走 [`fs_error_with_display`] ✓。
pub(crate) fn fs_error(
    instance: &Instance,
    error: pyawa_core::CapabilityCallError,
    display: &str,
) -> ExecError {
    fs_error_with_display(instance, error, &format!("'{display}'"))
}

/// 同 [`fs_error`]，但 `display` **原样**拼进消息（**一处真相**：errno ⇒ 类名／文案的映射只在这里 ✓）。
/// **从"消息用 display"还原 `filename` 对象**（round 108）：`display` 形如 `'…'`／`b'…'`
/// （外层是 Python repr ✓，转义序列照 repr 规则 ✓）⇒ 去掉外层引号并**反转义** ✓；
/// `b'…'` 交 `bytes`（参照对 bytes 路径给 bytes filename ✓）。
pub(crate) fn filename_object(instance: &Instance, display: &str) -> (NonNull<Header>, bool) {
    let trimmed = display.trim();
    let (is_bytes, inner) = if let Some(rest) = trimmed.strip_prefix("b'") {
        (true, rest.strip_suffix('\'').unwrap_or(rest))
    } else if let Some(rest) = trimmed.strip_prefix("b\"") {
        (true, rest.strip_suffix('"').unwrap_or(rest))
    } else if let Some(rest) = trimmed.strip_prefix('\'') {
        (false, rest.strip_suffix('\'').unwrap_or(rest))
    } else if let Some(rest) = trimmed.strip_prefix('"') {
        (false, rest.strip_suffix('"').unwrap_or(rest))
    } else {
        (false, trimmed)
    };
    let unescaped = unescape_display(inner);
    if is_bytes {
        (instance.new_bytes(&unescaped), true)
    } else {
        (
            instance
                .new_str_wtf8(&unescaped)
                .unwrap_or_else(|| instance.new_str("?")),
            false,
        )
    }
}

/// 反转义 Python repr 里的常见序列（`\\`／`\'`／`\"`／`\n`／`\r`／`\t`／`\xXX`／
/// `\uXXXX`／`\UXXXXXXXX`；其余原样保留 ✓）。
pub(crate) fn unescape_display(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    let hex_value = |digits: &[u8]| -> Option<u32> {
        let mut value = 0u32;
        for byte in digits {
            let digit = (*byte as char).to_digit(16)?;
            value = value * 16 + digit;
        }
        Some(value)
    };
    while index < bytes.len() {
        if bytes[index] != b'\\' || index + 1 >= bytes.len() {
            out.push(bytes[index]);
            index += 1;
            continue;
        }
        let next = bytes[index + 1];
        let simple = match next {
            b'\\' => Some(b'\\'),
            b'\'' => Some(b'\''),
            b'"' => Some(b'"'),
            b'n' => Some(b'\n'),
            b'r' => Some(b'\r'),
            b't' => Some(b'\t'),
            b'0' => Some(0),
            _ => None,
        };
        if let Some(byte) = simple {
            out.push(byte);
            index += 2;
            continue;
        }
        let (length, code) = match next {
            b'x' => (4, hex_value(bytes.get(index + 2..index + 4).unwrap_or(&[]))),
            b'u' => (6, hex_value(bytes.get(index + 2..index + 6).unwrap_or(&[]))),
            b'U' => (10, hex_value(bytes.get(index + 2..index + 10).unwrap_or(&[]))),
            _ => (0, None),
        };
        if let (Some(code), true) = (code, index + length <= bytes.len()) {
            let _ = pyawa_core::wtf8::encode_code_point(code, &mut out);
            index += length;
            continue;
        }
        // 不认识的转义 ⇒ 原样两个字符 ✓。
        out.push(b'\\');
        out.push(next);
        index += 2;
    }
    out
}

/// 取异常类对象（**借用**；`call_value` 只借用可调用对象 ✓）。
pub(crate) fn class_type_header(instance: &Instance, name: &str) -> NonNull<Header> {
    instance
        .type_named(name)
        .map(|class| class.cast::<Header>())
        .unwrap_or_else(|| {
            instance
                .type_named("OSError")
                .expect("OSError 已登记")
                .cast::<Header>()
        })
}

pub(crate) fn fs_error_with_display(
    instance: &Instance,
    error: pyawa_core::CapabilityCallError,
    display: &str,
) -> ExecError {
    match error {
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
            let text = name.and_then(strerror).unwrap_or("unknown error");
            // **构造真 OSError 三元组**（round 108）：参照的 OSError 带 `(errno, strerror, filename)`
            // 三个实参 ✓ ⇒ `e.errno`／`e.strerror`／**`e.filename`** 可读 ✓ —— 先前只有一条消息串 ✗
            // ⇒ 官方 `test_unicode_file_functions` 的 `exc.filename` 全 AttributeError ✗。
            // `display` 有时已带引号（`io` 那条约一层 `'…'`）⇒ 去掉一层再当 filename ✓。
            // **`display` 是"消息用的转义形态"**（`repr(path)` 去掉外层引号 ✓，非可打印字符写成
            // `\u2000` 一类 ✓）⇒ `filename` 要**还原成原名** ✓（参照的 `e.filename` 是原对象 ✓；
            // 官方 `test_unicode_file_functions` 的 `assertEqual(exc.filename, filename)` ✓）。
            let (filename_value, filename_is_bytes) = filename_object(instance, display);
            let errno_value = instance.new_int(errno as i64);
            let strerror_value = instance.new_str(text);
            let exception = pyawa_core::call_value(
                instance,
                class_type_header(instance, class),
                &[errno_value, strerror_value, filename_value],
                &[],
            );
            instance.release(errno_value);
            instance.release(strerror_value);
            instance.release(filename_value);
            let _ = filename_is_bytes;
            match exception {
                Ok(exception) => ExecError::Raised { exception: pyawa_core::RaiseRef::from_owned(instance, exception) },
                Err(error) => error,
            }
        }
        pyawa_core::CapabilityCallError::NotRegistered => {
            instance.raise_builtin_error("OSError", "`fs` 域未注册（`CP-2`）")
        }
        pyawa_core::CapabilityCallError::NotImplemented => {
            instance.raise_builtin_error("OSError", "`fs` 域的槽未实现（`CP-5`）")
        }
    }
}

/// **`_io.text_encoding(encoding, stacklevel=2)`**（round 268）：`io`／`pathlib`／`_pyio` 的
/// 编码提示入口 —— 参照实测：`encoding is None` ⇒ 返回字符串 **`"locale"`**；否则**原样返回**
/// （连非 `str` 的 `1` 也原样回交，**不**做类型检查 ✓）；`stacklevel` 只影响警告栈深（本层没有
/// `EncodingWarning` 通道 ⇒ 收下即可 ✓）。
pub(crate) fn text_encoding_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if args.is_empty() || args.len() > 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "text_encoding() takes 1 or 2 arguments ({} given)",
                args.len()
            ),
        ));
    }
    if args[0] == instance.singletons().none() {
        return Ok(instance.new_str("locale"));
    }
    Ok(instance.retain(args[0]))
}

/// **`open(file, mode='r', buffering=-1, encoding=None, errors=None, newline=None, …)`** ✓（task-18 ✓）。
///
/// 见本节的"口径（如实 ✗）"——`buffering`／`errors`／`closefd` 未实现 ✓；
/// `newline=` 的**读／写**口径都已接（缺口3 ✓，见 [`NewlineMode`]）；`.newlines` 也已接 ✓。
pub fn open_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(file_value) = args.first().copied().or_else(|| kwarg_of(instance, kwargs, "file")) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "open() missing required argument 'file' (pos 1)",
        ));
    };
    // **P3-38 S3b-2**：路径按 PEP 383 的 `surrogateescape` 编成 fs 原始字节（与 `posix` 面同一
    // 一处真相）⇒ 含孤立代理的文件名可真实打开；合法 UTF-8 字节零变化 ✓。
    let path = crate::posix_module::path_argument(instance, file_value, "open")?;
    let mode = args
        .get(1)
        .copied()
        .or_else(|| kwarg_of(instance, kwargs, "mode"))
        .and_then(|value| instance.text_of(value))
        .unwrap_or("r")
        .to_owned();
    let spec = match parse_mode(&mode) {
        Ok(spec) => spec,
        Err(message) => return Err(instance.raise_builtin_error("ValueError", &message)),
    };
    let mut encoding = args
        .get(3)
        .copied()
        .or_else(|| kwarg_of(instance, kwargs, "encoding"))
        .and_then(|value| instance.text_of(value))
        .unwrap_or("utf-8")
        .to_owned();
    // **`"locale"` 解析**（round 268）：`io.text_encoding(None)` 按参照返回字符串 `"locale"` ⇒
    // 到 `open` 这里要换成真实编码。**如实记 ✗**：本层没有 locale 能力通道 ⇒ 固定 **UTF-8**
    // （宿主实测 `locale.getencoding() == "UTF-8"`；`LANG=C` 一类的 ASCII locale 不建模 ✗）。
    if encoding == "locale" {
        encoding = "utf-8".to_owned();
    }
    // **`newline`**（缺口3 ✓）：第 6 个位置实参／关键字 ✓。`None`＝universal（默认）✓。
    // 校验次序照参照实测 ✓：类型（`TypeError`）⇒ 二进制档不许给非 `None`（`ValueError`）⇒ 取值。
    let newline_value = args
        .get(5)
        .copied()
        .or_else(|| kwarg_of(instance, kwargs, "newline"));
    let newline_mode = match newline_mode_of_value(instance, newline_value, "open", spec.binary) {
        Ok(mode) => mode,
        Err(error) => return Err(error),
    };
    let kind = match spec.kind {
        ModeKind::Read => open_flag::RDONLY,
        ModeKind::Write | ModeKind::Append | ModeKind::Create => open_flag::WRONLY,
    };
    let base = if spec.readable && spec.writable {
        open_flag::RDWR
    } else {
        kind
    };
    let mut flags = base;
    match spec.kind {
        ModeKind::Read => {}
        ModeKind::Write => flags |= open_flag::CREAT | open_flag::TRUNC,
        ModeKind::Append => flags |= open_flag::CREAT | open_flag::APPEND,
        // **`x`**：能力域**没有** `EXCL` 槽 ✗ ⇒ 先 `stat` 探存在（`FileExistsError` ✓），再以
        // `CREAT|TRUNC` 开 ✓ —— **如实** ✗：这中间有 TOCTOU 窗口（单进程自用无碍 ✓）。
        ModeKind::Create => {
            if instance.fs_stat(&path.bytes).is_ok() {
                return Err(instance.raise_builtin_error(
                    "FileExistsError",
                    &format!("[Errno 17] File exists: {}", path.display),
                ));
            }
            flags |= open_flag::CREAT | open_flag::TRUNC;
        }
    }
    // **`opener` 关键字**（round 97）：参照 `open(file, …, opener=fn)` 里由 `fn(file, flags, mode)`
    // 交出**打开好的 fd** ✓（`io.open` **不去 open `file` 本身** ✓）。`Lib/tempfile.py` 的
    // `NamedTemporaryFile`／`TemporaryFile` 全靠它 ✓ —— 先前完全忽略 `opener` ✗ ⇒ 直接按路径
    // （传进来的是**目录** ✓）打开 ⇒ `IsADirectoryError: '/tmp'` ✗（官方 `test_tempfile` 大半 ✗）。
    let opener = kwarg_of(instance, kwargs, "opener");
    let handle = if let Some(opener) = opener {
        let flags_value = instance.new_int(flags as i64);
        let mode_value = instance.new_int(0o666);
        let outcome = pyawa_core::executor::call::call_value(
            instance,
            opener,
            &[file_value, flags_value, mode_value],
            &[],
        );
        instance.release(flags_value);
        instance.release(mode_value);
        let returned = outcome?;
        let fd = instance.int_of(returned).and_then(|value| value.to_i64());
        instance.release(returned);
        let Some(fd) = fd else {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "opener returned a non-integer fd",
            ));
        };
        if fd < 0 {
            return Err(instance.raise_builtin_error(
                "OSError",
                "opener returned a negative fd",
            ));
        }
        fd as u64
    } else {
        match instance.fs_open(&path.bytes, flags, 0o666) {
            Ok(handle) => handle,
            Err(error) => return Err(fs_error_with_display(instance, error, &path.display)),
        }
    };
    let mut raw: Vec<u8> = Vec::new();
    if spec.readable {
        match read_all(instance, handle) {
            Ok(bytes) => raw = bytes,
            Err(error) => {
                let _ = instance.fs_close(handle);
                return Err(fs_error_with_display(instance, error, &path.display));
            }
        }
    }
    let text_data = if spec.binary {
        None
    } else if spec.readable {
        match instance.decode_with_encoding(&raw, &encoding) {
            Ok(decoded) => {
                let text = instance.text_of(decoded).map(|value| value.to_owned()).unwrap_or_default();
                instance.release(decoded);
                Some(text)
            }
            Err(error) => {
                let _ = instance.fs_close(handle);
                return Err(error);
            }
        }
    } else {
        Some(String::new())
    };
    let Some(ty) = instance.type_named("FileIO") else {
        let _ = instance.fs_close(handle);
        return Err(instance.raise_builtin_error("RuntimeError", "`_io.FileIO` 未登记"));
    };
    let attributes = instance.new_dict();
    let handle_value = instance.new_int(handle as i64);
    instance.dict_set(attributes, "_handle", handle_value);
    let data_value = match &text_data {
        Some(text) => instance.new_str(text),
        None => instance.new_bytes(&raw),
    };
    instance.dict_set(attributes, "_data", data_value);
    let position = instance.new_int(0);
    instance.dict_set(attributes, "_pos", position);
    for (name, value) in [
        ("_binary", spec.binary),
        ("_readable", spec.readable),
        ("_writable", spec.writable),
        ("_append", spec.kind == ModeKind::Append),
        ("_closed", false),
        ("closed", false),
        ("_dirty", false),
    ] {
        let flag = instance.new_bool(value);
        instance.dict_set(attributes, name, flag);
    }
    // **universal newline 读口径**（缺口3 ✓）：整数码，见 [`NewlineMode`] ✓。
    let newline_attr = instance.new_int(newline_mode.code());
    instance.dict_set(attributes, "_newline", newline_attr);
    // **`.newlines` 追踪状态**（本轮 ✓）：掩码 ＋ "整块已扫" 标志（首次读才扫，见 [`scan_newlines_once`]）。
    let mask_attr = instance.new_int(0);
    instance.dict_set(attributes, "_newlines_mask", mask_attr);
    let scanned_attr = instance.new_bool(false);
    instance.dict_set(attributes, "_newlines_scanned", scanned_attr);
    // **`f.name`**：路径形状跟实参走（str ⇒ str、bytes ⇒ bytes）；不拿 repr 显示形冒充。
    let name_value = if path.want_bytes {
        instance.new_bytes(&path.bytes)
    } else {
        crate::posix_module::decode_path_text(instance, &path.bytes)?
    };
    instance.dict_set(attributes, "_name", name_value);
    let mode_value = instance.new_str(&mode);
    instance.dict_set(attributes, "mode", mode_value);
    let encoding_value = instance.new_str(&encoding);
    instance.dict_set(attributes, "_encoding", encoding_value);
    let object = instance.alloc(pyawa_core::AttributeObject::new(
        ty,
        core::cell::RefCell::new(Some(attributes)),
    ));
    Ok(object.into_raw().cast::<Header>())
}

// ==== `_io.TextIOWrapper`（task-19 第 3 轮 ✓）：读路径 ＋ 写翻译 ✓ ================================
//
// **动因** ✓：`Lib/tokenize.py::open` 就是 `TextIOWrapper(buffer, encoding, line_buffering=True)` ✓
// （`buffer` 是 `builtins.open(name,'rb')` 的二进制层 ✓）⇒ `linecache.updatecache` 一族（⇒ `traceback`
// 的源码行 ✓）都要它 ✓。**范围** ✓：读（`read`／`readline`／`readlines`／迭代／`with` ✓）；
// 写（`write`／`writelines`：按 `newline=` 翻译后编码写底层 ✓，`flush`／`seek`／`tell` 仍委派二进制层 ✓）；
// `newline=` 的读写口径、`.newlines` 属性（本轮 ✓，见 [`NewlineMode`]／[`scan_newlines_once`]）；
// **如实边界** ✗：`buffering` 语义／文本层自己的 seek cookie 未建模（`seek`／`tell` 走底层 ✓）。
//
// 口径 ✓：解码走 [`Instance::decode_with_encoding`] **一处真相** ✓（与 `bytes.decode` 同一处 ✓）；
// 状态全在**实例字典** ✓（`_buffer`／`_encoding`／`_text`／`_pos`／`_closed`／`_newlines_mask` ✓，
// 不新增载荷类型 ✓）。

/// 取 `(self, 其余实参)` 或报"缺 self" ✓。
pub(crate) fn text_wrapper_self<'a>(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &'a [NonNull<Header>],
) -> Result<(NonNull<Header>, &'a [NonNull<Header>]), ExecError> {
    this_of(bound, args)
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "TextIOWrapper 方法缺少 self"))
}

/// 从 `kwargs` 取一个字符串参数 ✓。
pub(crate) fn text_wrapper_kwarg(
    instance: &Instance,
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
    name: &str,
) -> Option<String> {
    kwargs
        .iter()
        .find(|(key, _)| instance.text_of(*key) == Some(name))
        .and_then(|(_, value)| instance.text_of(*value))
        .map(|text| text.to_owned())
}

/// 实例上的字符串属性 ✓。
pub(crate) fn text_wrapper_text(instance: &Instance, this: NonNull<Header>, name: &str) -> Option<String> {
    instance
        .attribute_optional_of(this, name)
        .ok()
        .flatten()
        .and_then(|value| instance.text_of(value))
        .map(|text| text.to_owned())
}

pub(crate) fn text_wrapper_closed(instance: &Instance, this: NonNull<Header>) -> bool {
    instance
        .attribute_optional_of(this, "_closed")
        .ok()
        .flatten()
        .and_then(|value| instance.truthiness_of(value).ok())
        .unwrap_or(false)
}

/// **`TextIOWrapper(buffer, encoding=None, errors=None, newline=None, …)`** ✓。
pub(crate) fn text_wrapper_init(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, rest) = text_wrapper_self(instance, bound, args)?;
    let Some(buffer) = rest.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "TextIOWrapper 要一个二进制层（buffer）",
        ));
    };
    let encoding = rest
        .get(1)
        .and_then(|value| instance.text_of(*value))
        .map(|text| text.to_owned())
        .or_else(|| text_wrapper_kwarg(instance, kwargs, "encoding"))
        .unwrap_or_else(|| "utf-8".to_owned());
    // **`newline`**（缺口3 ✓）：第 4 个位置实参／关键字 ✓（`TextIOWrapper(buffer, encoding,
    // errors, newline, line_buffering, …)`）；`None`＝universal（默认）✓。
    let newline_value = rest
        .get(3)
        .copied()
        .or_else(|| kwarg_of(instance, kwargs, "newline"));
    let newline_mode = newline_mode_of_value(instance, newline_value, "TextIOWrapper", false)?;
    let buffer = instance.retain(buffer);
    set_attr(instance, this, "_buffer", buffer);
    let newline_attr = instance.new_int(newline_mode.code());
    set_attr(instance, this, "_newline", newline_attr);
    let encoding_value = instance.new_str(&encoding);
    set_attr(instance, this, "_encoding", encoding_value);
    let encoding_mirror = instance.new_str(&encoding);
    set_attr(instance, this, "encoding", encoding_mirror);
    // **不预设 `mode`** ✓（参照的 `TextIOWrapper` 就没这个属性 ✓ —— `tokenize.open` 自己会赋
    // `text.mode = 'r'` ✓；实例字典可写 ✓）。
    let zero = instance.new_int(0);
    set_attr(instance, this, "_pos", zero);
    let closed = instance.new_bool(false);
    set_attr(instance, this, "_closed", closed);
    // **`closed` 的实例镜像** ✓（基类那份是**类级**的 ✓ ⇒ 关掉后读实例属性还是 False ✗ ——
    // 实测 `t.close(); t.closed` 参照给 True ✓）。
    let mirror = instance.new_bool(false);
    set_attr(instance, this, "closed", mirror);
    let nothing = instance.singletons().none();
    set_attr(instance, this, "_text", nothing);
    // **`.newlines` 追踪状态**（本轮 ✓）：掩码 ＋ "整块已扫" 标志（读触发，见 [`scan_newlines_once`]）。
    let mask_attr = instance.new_int(0);
    set_attr(instance, this, "_newlines_mask", mask_attr);
    let scanned_attr = instance.new_bool(false);
    set_attr(instance, this, "_newlines_scanned", scanned_attr);
    Ok(instance.retain(this))
}

/// `TextIOWrapper.__getattr__(name)`（round 95）：未定义的名字委派给二进制层 ✓。
pub(crate) fn text_wrapper_getattr(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "__getattr__ 缺少 self"));
    };
    let Some(name) = args.first().copied().and_then(|value| instance.text_of(value)) else {
        return Err(instance.raise_builtin_error("TypeError", "__getattr__ 的名字要是 str"));
    };
    // **只委派"流操作"那一族**（round 95 收紧 ✗）：参照的 `io.TextIOWrapper(buffer)` **没有** `mode`
    // 属性 ✓（`open()` 才在包装后设它 ✓）⇒ 宽委派会让 `hasattr(t,"mode")` 变 True 而**偏离参照** ✗
    //（官方夹具 `fstring_io_shapes` 逐字节钉着 `enc utf-8 has-mode False` ✗）。
    const DELEGATED: [&str; 10] = [
        "fileno", "isatty", "seek", "tell", "flush", "writable", "readable", "seekable", "truncate",
        "closed",
    ];
    if !DELEGATED.contains(&name) {
        return Err(instance.raise_builtin_error("AttributeError", name));
    }
    let Some(buffer) = instance.attribute_optional_of(this, "_buffer").ok().flatten() else {
        return Err(instance.raise_builtin_error("AttributeError", name));
    };
    let found = instance.attribute_optional_of(buffer, name).ok().flatten();
    instance.release(buffer);
    match found {
        Some(value) => Ok(value),
        None => Err(instance.raise_builtin_error("AttributeError", name)),
    }
}

/// **整段解码并缓存** ✓：第一次读时把底层 `read()` 全取来 ✓，按 `encoding` 解码 ✓（一处真相 ✓）。
pub(crate) fn text_wrapper_ensure_text(instance: &Instance, this: NonNull<Header>) -> Result<NonNull<Header>, ExecError> {
    let cached = instance.attribute_optional_of(this, "_text")?;
    if let Some(value) = cached {
        if value != instance.singletons().none() {
            return Ok(value);
        }
    }
    let buffer = instance
        .attribute_optional_of(this, "_buffer")?
        .ok_or_else(|| instance.raise_builtin_error("ValueError", "I/O operation on closed file."))?;
    let read = instance
        .attribute_optional_of(buffer, "read")?
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "底层的 buffer 没有 read"))?;
    let raw = pyawa_core::executor::call::call_value(instance, read, &[], &[])?;
    let encoding = text_wrapper_text(instance, this, "_encoding").unwrap_or_else(|| "utf-8".to_owned());
    let text = if instance.bytes_value(raw).is_some() {
        let raw_bytes = instance.bytes_value(raw).map(|bytes| bytes.to_vec()).unwrap_or_default();
        let decoded = instance.decode_with_encoding(&raw_bytes, &encoding)?;
        decoded
    } else {
        instance.retain(raw)
    };
    set_attr(instance, this, "_text", text);
    let zero = instance.new_int(0);
    set_attr(instance, this, "_pos", zero);
    Ok(text)
}

pub(crate) fn text_wrapper_position(instance: &Instance, this: NonNull<Header>) -> usize {
    instance
        .attribute_optional_of(this, "_pos")
        .ok()
        .flatten()
        .and_then(|value| instance.int_value(value))
        .unwrap_or(0)
        .max(0) as usize
}

/// `read(size=-1)` ✓（universal newline 按 `newline=` 口径断／译，见 [`NewlineMode`] ✓）。
pub(crate) fn text_wrapper_read(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, rest) = text_wrapper_self(instance, bound, args)?;
    if text_wrapper_closed(instance, this) {
        return closed_error(instance);
    }
    let text = text_wrapper_ensure_text(instance, this)?;
    let Some(all) = instance.text_of(text).map(|value| value.to_owned()) else {
        return Err(instance.raise_builtin_error("TypeError", "TextIOWrapper 的内容不是 str"));
    };
    let characters: Vec<char> = all.chars().collect();
    let start = text_wrapper_position(instance, this).min(characters.len());
    let size = rest.first().and_then(|value| instance.int_value(*value)).unwrap_or(-1);
    let mode = newline_mode_of(instance, this);
    // **`.newlines` 追踪**（本轮 ✓）：`read(0)` 不触发；其余读档首次真读扫整块（见 [`scan_newlines_once`]）。
    if size != 0 && mode.tracks_newlines() {
        scan_newlines_once(instance, this, &all);
    }
    let (piece, end) = text_read_from(&characters, start, size, mode);
    let position = instance.new_int(end as i64);
    set_attr(instance, this, "_pos", position);
    Ok(instance.new_str(&piece))
}

/// `readline(size=-1)` ✓（universal newline 按 `newline=` 口径断／译；末尾没换行也给这一段 ✓）。
pub(crate) fn text_wrapper_readline(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, rest) = text_wrapper_self(instance, bound, args)?;
    if text_wrapper_closed(instance, this) {
        return closed_error(instance);
    }
    let text = text_wrapper_ensure_text(instance, this)?;
    let Some(all) = instance.text_of(text).map(|value| value.to_owned()) else {
        return Err(instance.raise_builtin_error("TypeError", "TextIOWrapper 的内容不是 str"));
    };
    let characters: Vec<char> = all.chars().collect();
    let start = text_wrapper_position(instance, this).min(characters.len());
    let limit = rest.first().and_then(|value| instance.int_value(*value)).unwrap_or(-1);
    let mode = newline_mode_of(instance, this);
    // **`.newlines` 追踪**（本轮 ✓）：`readline(0)` 也触发（参照实测 ✓）。
    if mode.tracks_newlines() {
        scan_newlines_once(instance, this, &all);
    }
    let (piece, end) = text_readline_from(&characters, start, limit, mode);
    let position = instance.new_int(end as i64);
    set_attr(instance, this, "_pos", position);
    Ok(instance.new_str(&piece))
}

/// `readlines()` ✓。
pub(crate) fn text_wrapper_readlines(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, _) = text_wrapper_self(instance, bound, args)?;
    let mut lines: Vec<NonNull<Header>> = Vec::new();
    loop {
        let line = text_wrapper_readline(instance, Some(this), &[], &[])?;
        let empty = instance.text_of(line).map(|text| text.is_empty()).unwrap_or(true);
        if empty {
            break;
        }
        lines.push(line);
    }
    Ok(instance.new_list(lines))
}

pub(crate) fn text_wrapper_self_ref(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, _) = text_wrapper_self(instance, bound, args)?;
    Ok(instance.retain(this))
}

pub(crate) fn text_wrapper_next(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, _) = text_wrapper_self(instance, bound, args)?;
    let line = text_wrapper_readline(instance, Some(this), &[], &[])?;
    let empty = instance.text_of(line).map(|text| text.is_empty()).unwrap_or(true);
    if empty {
        return Err(instance.raise_builtin_error("StopIteration", ""));
    }
    Ok(line)
}

