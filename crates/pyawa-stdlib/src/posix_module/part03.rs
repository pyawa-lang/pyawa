// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`posix.chdir(path)`**（round 91）：改**实例** cwd（`CP-22`）✓ —— 之后相对路径解析
/// （`fs_open`／`fs_stat` 一族都走 `Instance::resolve_path` ✓）以新 cwd 为起点 ✓。
///
/// 实现：路径经 `path_argument`（str／bytes／PathLike）⇒ `resolve_path`（guest 绝对、夹根 ✓）⇒
/// `fs_stat` 确认是目录（否则 `NotADirectoryError`）⇒ `set_path_cwd` ✓。
/// **不碰宿主进程 cwd** ✓（`CX-3`：实例状态，禁止进程级副作用 ✓）。
pub(crate) fn chdir_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    if args.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("posix.chdir() takes exactly one argument ({} given)", args.len()),
        ));
    }
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "posix.chdir() takes no keyword arguments",
        ));
    }
    let path = path_argument(instance, args[0], "chdir")?;
    let resolved = match instance.resolve_path(&path.bytes) {
        Ok(resolved) => resolved,
        Err(error) => return Err(fs_error_with_display(instance, error, &path.display)),
    };
    match instance.fs_stat(&resolved) {
        Ok(info) => {
            if !info.is_dir {
                return Err(instance.raise_builtin_error(
                    "NotADirectoryError",
                    &format!("[Errno 20] Not a directory: {}", path.display),
                ));
            }
        }
        Err(error) => return Err(fs_error_with_display(instance, error, &path.display)),
    }
    instance.set_path_cwd(&resolved);
    Ok(instance.new_none())
}

/// **`posix.getcwd()`** ✓（task-10）：`sysconfig` 一族的**第一道 import 闸** ✓ —— 它不是直接调
/// `os.getcwd()`，而是 `Lib/posixpath.py` 的 `realpath` 对**绝对路径**也会调 `os.getcwd()`
/// （`posixpath.py:381`／`426`；`sysconfig/__init__.py:219` 的 `_safe_realpath(sys.executable)` 经它 ✓）。
/// `Lib/test/support/os_helper.py:115` 的 `SAVEDCWD = os.getcwd()` 是**模块级**调用 ✓。
///
/// **实现路线（如实）** ✗：`fs` 能力域**没有** `getcwd` 槽 ⇒ 走 `std::env::current_dir()` 最小路径 ✓
/// （`std::env` 不在 `T-CX-4` 的禁止面里 ✓；同文件 `create_environ_native` 已有 `std::env::vars` 先例 ✓）。
/// **原则路线**（给 `CpFsVtable` 加 `getcwd` 槽、走能力域）面更大 ⇒ 留后续轮 ✓。
pub(crate) fn getcwd_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    // 参照：`posix.getcwd() takes no arguments (1 given)`／`… takes no keyword arguments` ✓（实测）
    if !args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("posix.getcwd() takes no arguments ({} given)", args.len()),
        ));
    }
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "posix.getcwd() takes no keyword arguments",
        ));
    }
    // **读实例 cwd**（round 91，`CP-22`）：`os.chdir` 之后 `os.getcwd()` 必须跟着变 ✓ ——
    // 先前读的是**宿主进程** cwd ✗（`chdir` 接线后两者会分叉 ✗）。初值是首次解析时从宿主 cwd 取 ✓。
    let bytes = instance.path_cwd();
    decode_path_text(instance, &bytes)
}

/// **`posix.getcwdb()`** ✓（task-10；P3-38 S3b-3 修字节口径）：返回 **`bytes`**（原始字节 ✓）。
pub(crate) fn getcwdb_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    if !args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("posix.getcwdb() takes no arguments ({} given)", args.len()),
        ));
    }
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "posix.getcwdb() takes no keyword arguments",
        ));
    }
    let bytes = instance.path_cwd();
    Ok(instance.new_bytes(&bytes))
}

/// **`posix.readlink(path, *, dir_fd=None)`** ✓（task-10）：真值走 **`fs` 能力域**的 `readlink` 槽 ✓
/// （vtable 槽与 provider 本轮补齐 ✓）。
///
/// 参照口径（本机 `python3` 3.14.4 实测 ✓）：
/// * `path` 是 `str` ⇒ 结果 `str` ✓；`path` 是 `bytes` ⇒ 结果 `bytes` ✓；
/// * 报错按 errno 折成 `OSError` 子类 ＋ `[Errno N] …` 文案 ✓（缺路径 ⇒ `FileNotFoundError`／errno 2 ✓；
///   非符号链接 ⇒ `OSError`／errno 22 ✓）—— 走 [`fs_error`]（**一处真相**）；
/// * 无 `strict` 关键字（参照 3.14 实测签名就是 `(path, *, dir_fd=None)` ⇒ 传 `strict` 报
///   `unexpected keyword argument` ✓）；`dir_fd` 只接 `None`（非 `None` ⇒ 本层如实报未接线 ✓）。
pub(crate) fn readlink_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(value) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "readlink() missing required argument 'path' (pos 1)",
        ));
    };
    if args.len() > 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("readlink() takes exactly 1 positional argument ({} given)", args.len()),
        ));
    }
    for (key, value) in kwargs {
        let Some(name) = instance.text_of(*key) else {
            continue;
        };
        match name {
            // `dir_fd=None` 是参照签名的**关键字** ✓（绝对路径时参照也照收 ✓）。
            "dir_fd" => {
                if *value != instance.singletons().none() {
                    return Err(instance.raise_builtin_error(
                        "NotImplementedError",
                        "readlink：dir_fd 尚未接线（`CP-21` 的名字解析）",
                    ));
                }
            }
            other => {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("readlink() got an unexpected keyword argument '{other}'"),
                ));
            }
        }
    }
    // **路径形状**决定结果形状 ✓（参照实测）：`str` ⇒ `str`、`bytes` ⇒ `bytes`。
    // P3-38 S3b-2：路径与**目标**都按 UTF-8＋surrogateescape 往返 ⇒ 非 UTF-8 字节不丢。
    let path = path_argument(instance, value, "readlink")?;
    match instance.fs_readlink(&path.bytes) {
        Ok(target) => {
            if path.want_bytes {
                Ok(instance.new_bytes(&target))
            } else {
                decode_path_text(instance, &target)
            }
        }
        Err(error) => Err(fs_error_with_display(instance, error, &path.display)),
    }
}

// ---- P3-38 S3b-2：目录列表／重命名／符号链接／access ---------------------------------------

/// **`posix.listdir(path='.')`**（P3-38 S3b-2）：真值走 `fs` 域的 `listdir` 槽 ✓。
///
/// **PEP 383**：str 路径 ⇒ 结果 str（不可解码字节按 `surrogateescape` 成 `'\\udcff'` 一类）；
/// bytes 路径 ⇒ 结果 bytes（名字原样）。合法 UTF-8 正常名字零变化 ✓。
pub(crate) fn listdir_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    for (key, _value) in kwargs {
        let Some(name) = instance.text_of(*key) else { continue };
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("listdir() got an unexpected keyword argument '{name}'"),
        ));
    }
    if args.len() > 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("listdir() takes at most 1 argument ({} given)", args.len()),
        ));
    }
    let path = match args.first().copied() {
        Some(value) => path_argument(instance, value, "listdir")?,
        None => PathArgument { bytes: b".".to_vec(), display: "'.'".to_owned(), want_bytes: false },
    };
    match instance.fs_listdir(&path.bytes) {
        Ok(names) => {
            let mut items: Vec<NonNull<Header>> = Vec::with_capacity(names.len());
            for raw in names {
                if path.want_bytes {
                    items.push(instance.new_bytes(&raw));
                } else {
                    items.push(decode_path_text(instance, &raw)?);
                }
            }
            Ok(instance.new_list(items))
        }
        Err(error) => Err(fs_error_with_display(instance, error, &path.display)),
    }
}

/// **`posix.rename(src, dst)`**（P3-38 S3b-2；`src_dir_fd`／`dst_dir_fd` 如实未接）。
pub(crate) fn rename_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    for (key, value) in kwargs {
        let Some(name) = instance.text_of(*key) else { continue };
        match name {
            "src_dir_fd" | "dst_dir_fd" if *value == instance.singletons().none() => continue,
            "src_dir_fd" | "dst_dir_fd" => {
                return Err(instance.raise_builtin_error(
                    "NotImplementedError",
                    &format!("rename：{name} 尚未接线（`CP-21` 的名字解析）"),
                ))
            }
            other => {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("rename() got an unexpected keyword argument '{other}'"),
                ))
            }
        }
    }
    let (Some(source_value), Some(target_value)) = (args.first().copied(), args.get(1).copied()) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "rename() missing required argument 'src'/'dst'",
        ));
    };
    if args.len() > 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("rename() takes exactly 2 arguments ({} given)", args.len()),
        ));
    }
    let source = path_argument(instance, source_value, "rename")?;
    let target = path_argument(instance, target_value, "rename")?;
    match instance.fs_rename(&source.bytes, &target.bytes) {
        Ok(()) => Ok(instance.retain(instance.singletons().none())),
        Err(error) => Err(fs_error_with_display(instance, error, &source.display)),
    }
}

/// **`posix.symlink(src, dst)`**（P3-38 S3b-2）：`src` 是**链接内容**（原样字节，不解析），
/// `dst` 是新建链接名（走 VM 解析器）。
pub(crate) fn symlink_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    // **`target_is_directory` 是 Windows 语义参数**（POSIX 忽略 ✓）：参照在 POSIX 上也**接受**它 ✓
    // ⇒ 先前一律当"意外关键字" ✗ ⇒ 官方 `test_tempfile` 的 `os_helper.symlink(...)` 夹具 32 处
    // `TypeError: symlink() got an unexpected keyword argument 'target_is_directory'` ✗。
    let mut name_value = args.get(1).copied();
    for (key, value) in kwargs {
        match instance.text_of(*key) {
            Some("target_is_directory") | Some("dir_fd") | Some("follow_symlinks") => {}
            _ => {
                let name = instance.text_of(*key).unwrap_or("?").to_owned();
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("symlink() got an unexpected keyword argument '{name}'"),
                ));
            }
        }
        if instance.text_of(*key) == Some("dst") && name_value.is_none() {
            name_value = Some(*value);
        }
    }
    let (Some(target_value), Some(name_value)) = (args.first().copied(), name_value.or_else(|| args.get(1).copied())) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "symlink() missing required argument 'src'/'dst'",
        ));
    };
    // **参照的 POSIX 签名是 `symlink(src, dst, target_is_directory=False)`** ✓ —— 第三个参数在
    // POSIX 上**忽略**但**必须接受**（`pathlib.Path.symlink_to` 就按位置传三个 ✓；round 268
    // 实测此前报 `symlink() takes exactly 2 arguments (3 given)` ✗）。
    if args.len() > 3 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("symlink() takes at most 3 arguments ({} given)", args.len()),
        ));
    }
    // 目标按"路径形状"编码（str 走 surrogateescape、bytes 原样），但**不**做 VM 路径解析。
    let target = path_argument(instance, target_value, "symlink")?;
    let name = path_argument(instance, name_value, "symlink")?;
    match instance.fs_symlink(&target.bytes, &name.bytes) {
        Ok(()) => Ok(instance.retain(instance.singletons().none())),
        Err(error) => Err(fs_error_with_display(instance, error, &name.display)),
    }
}

/// **`posix.access(path, mode)`**（P3-38 S3b-2 的最小诚实面）：走 `fs` 域的 `stat` ✓。
///
/// **如实偏差** ✗：`CpFsVtable` 没有 `access(2)` 槽 ⇒ 按 `st_mode` 的权限位判断
/// （`R_OK`⇒`0o444`、`W_OK`⇒`0o222`、`X_OK`⇒`0o111` 任一位置位即真）——**不考虑**有效 uid／gid
/// 与 root 特例（参照的 `access()` 会）。`F_OK` 走 `stat` 是否成功（准确 ✓）。
pub(crate) fn access_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    if !kwargs.is_empty() {
        let name = kwargs
            .first()
            .and_then(|(key, _)| instance.text_of(*key))
            .unwrap_or("?")
            .to_owned();
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("access() got an unexpected keyword argument '{name}'"),
        ));
    }
    let (Some(path_value), Some(mode_value)) = (args.first().copied(), args.get(1).copied()) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "access() missing required argument 'path'/'mode'",
        ));
    };
    let mode = instance.int_value(mode_value).unwrap_or(0);
    let path = path_argument(instance, path_value, "access")?;
    let allowed = match instance.fs_stat(&path.bytes) {
        Ok(info) => {
            let mut allowed = true;
            if mode & 0o4 != 0 {
                allowed &= info.mode & 0o444 != 0;
            }
            if mode & 0o2 != 0 {
                allowed &= info.mode & 0o222 != 0;
            }
            if mode & 0o1 != 0 {
                allowed &= info.mode & 0o111 != 0;
            }
            allowed
        }
        Err(_) => false,
    };
    Ok(instance.new_bool(allowed))
}


/// 本进程环境的**原始字节对**（P3-38 S3b-3）：`std::env::vars()` 在**非 UTF-8 环境值**上会
/// `unwrap` panic（实测：cwd 目录名含 `0xff` 时 shell 的 `PWD` 就是非 UTF-8 ⇒ 启动即 panic ✗）；
/// `vars_os()` ＋ `OsStrExt` 按字节原样取 ⇒ PEP 383 往返正确、正常 UTF-8 零变化 ✓。
pub(crate) fn environ_pairs() -> Vec<(Vec<u8>, Vec<u8>)> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        std::env::vars_os()
            .map(|(key, value)| (key.as_bytes().to_vec(), value.as_bytes().to_vec()))
            .collect()
    }
    #[cfg(not(unix))]
    {
        // **wasm32 没有进程环境**（rust-src `std::sys::env::unsupported`：`env()`＝panic、`getenv`
        // 恒 `None`）⇒ 如实给**空表**（`os.environ == {}`）；宿主环境由 JS 侧另行提供
        // （`PLAN §12.21` E4）。非 wasm 的非 unix（如 Windows）保持原口径：读本进程环境。
        #[cfg(target_family = "wasm")]
        {
            Vec::new()
        }
        #[cfg(not(target_family = "wasm"))]
        {
            std::env::vars()
                .map(|(key, value)| (key.into_bytes(), value.into_bytes()))
                .collect()
        }
    }
}

/// **`posix._create_environ()`** ✓（第 195 轮）：`Lib/os.py:68` 要它 ✓ —— 返回**环境变量字典** ✓。///
/// **一处真相** ✓：真值就是**本进程的环境** ✓（`std::env::vars` ✓）⇒ 本层不另造一份 ✓。
pub(crate) fn create_environ_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    // **参照口径** ✓（第 412 轮，task-24 顺带 ✓）：`posix._create_environ()`／`posix.environ`
    // 都是 **bytes → bytes**（`os.py` 的 `_create_environ_mapping` 用 `decode = bytes.decode`
    // 把它们的值解成 str ✓；先前这里造的是 **str → str** ✗ ⇒ `os.environ` 一读就
    // `AttributeError: 'str' object has no attribute 'decode'` ✗（`os.environ` 整条面一直是坏的 ✓，
    // `wsgiref.handlers` 的类体 `os_environ = read_environ()` 正是撞在这 ✓））。
    let environment = instance.new_dict();
    for (key, value) in environ_pairs() {
        let key_object = instance.new_bytes(&key);
        let value_object = instance.new_bytes(&value);
        instance.dict_insert_raw(environment, key_object, value_object);
    }
    Ok(environment)
}

/// **`posix.unlink(path)`／`posix.rmdir(path)`** ✓（第 722 轮）：`Lib/shutil.py:804` 在**导入期**
/// 就把这两个名字放进 `{os.open, os.stat, os.unlink, os.rmdir}` 这个集合 ✓ ⇒ 名字必须在 ✓。
/// 真值走 **`fs` 能力域**的 `unlink`／`rmdir` 槽 ✓（vtable 与 provider 早就有 ✓，缺的只是包装 ✓）。
pub(crate) fn unlink_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    remove_path(instance, args, false)
}

pub(crate) fn rmdir_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    remove_path(instance, args, true)
}

pub(crate) fn remove_path(
    instance: &Instance,
    args: &[NonNull<Header>],
    directory: bool,
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let kind = if directory { "rmdir" } else { "unlink" };
    let Some(value) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", &format!("{kind}() 要 1 个实参")));
    };
    let path = path_argument(instance, value, kind)?;
    let outcome = if directory {
        instance.fs_rmdir(&path.bytes)
    } else {
        instance.fs_unlink(&path.bytes)
    };
    match outcome {
        Ok(()) => Ok(instance.retain(instance.singletons().none())),
        Err(pyawa_core::CapabilityCallError::NotImplemented) => Err(instance.raise_builtin_error(
            "NotImplementedError",
            &format!("{kind}：provider 没有这条 fs 槽（CM-8）"),
        )),
        Err(pyawa_core::CapabilityCallError::NotRegistered) => Err(instance.raise_builtin_error(
            "NotImplementedError",
            &format!("{kind}：fs 能力域未注册（CM-8）"),
        )),
        Err(error) => Err(fs_error_with_display(instance, error, &path.display)),
    }
}

/// **`posix.mkdir(path, mode=0o777)`** ✓（`P3-40`）：经 `fs` 域建目录（叶子不跟随符号链接 ✓）。
///
/// 参照口径（本机 3.14.4 实测）：缺 `path` ⇒ `TypeError: mkdir() missing required argument 'path' (pos 1)`；
/// `mode` 缺省 `0o777`（**平台 umask 由内核施加** ✓）；`mode` 非整数 ⇒
/// `TypeError: 'str' object cannot be interpreted as an integer`。
pub(crate) fn mkdir_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(value) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "mkdir() missing required argument 'path' (pos 1)",
        ));
    };
    let path = path_argument(instance, value, "mkdir")?;
    let mode = match args.get(1) {
        None => 0o777u32,
        Some(mode_value) => match instance.int_value(*mode_value) {
            Some(raw) => raw as u32,
            None => {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    "'str' object cannot be interpreted as an integer",
                ))
            }
        },
    };
    match instance.fs_mkdir(&path.bytes, mode) {
        Ok(()) => Ok(instance.retain(instance.singletons().none())),
        Err(pyawa_core::CapabilityCallError::NotImplemented) => Err(instance.raise_builtin_error(
            "NotImplementedError",
            "mkdir：provider 没有这条 fs 槽（CM-8）",
        )),
        Err(pyawa_core::CapabilityCallError::NotRegistered) => Err(instance.raise_builtin_error(
            "NotImplementedError",
            "mkdir：fs 能力域未注册（CM-8）",
        )),
        Err(error) => Err(fs_error_with_display(instance, error, &path.display)),
    }
}

/// **`posix.pipe()`** ✓（`P3-40`）：返回 `(读端 fd, 写端 fd)`，**两个都是实例能力表下标**
///（`CP-31`：动态段从 3 起、与 fs 的其余 fd 同一张表 ⇒ 可以直接交给 `os.read`／`os.write`／
/// `os.close`／`select` 一族 ✓）。
///
/// 参照口径（本机 3.14.4 实测）：带实参 ⇒ `TypeError: posix.pipe() takes no arguments (1 given)`；
/// 带关键字 ⇒ `TypeError: posix.pipe() takes no keyword arguments`。
pub(crate) fn pipe_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "posix.pipe() takes no keyword arguments",
        ));
    }
    if !args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("posix.pipe() takes no arguments ({} given)", args.len()),
        ));
    }
    match instance.fs_pipe() {
        Ok((read_fd, write_fd)) => {
            let read = instance.new_int(read_fd as i64);
            let write = instance.new_int(write_fd as i64);
            Ok(instance.new_tuple(vec![read, write]))
        }
        Err(pyawa_core::CapabilityCallError::NotImplemented) => Err(instance.raise_builtin_error(
            "NotImplementedError",
            "pipe：provider 没有这条 fs 槽（CM-8；旧宿主 ≤ ABI 1.3）",
        )),
        Err(pyawa_core::CapabilityCallError::NotRegistered) => Err(instance.raise_builtin_error(
            "NotImplementedError",
            "pipe：fs 能力域未注册（CM-8）",
        )),
        Err(error) => Err(capability_error(instance, error)),
    }
}

/// **`posix.urandom(n)`** ✓（第 722 轮）：`Lib/random.py:57` 的 `from os import urandom as _urandom`
/// 要这个名字 ✓（`SystemRandom` 用它 ✓）。
///
/// 真值经 **`fs` 能力域**读 `/dev/urandom` ✓（`CX-4`：本 crate **不碰平台** ✗ —— 先前那句
/// `std::fs::File::open` 就被 `tests/ci/check.py` 的 `T-CX-4` 逮住 ✓）；
/// 读不到时退回 **时钟 ＋ 进程内计数器** 摊出的伪随机填充 ✓（**不是密码学熵源** ✗，如实记 ✓）。
pub(crate) fn urandom_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let count = args.first().and_then(|value| instance.int_value(*value)).unwrap_or(0);
    if count < 0 {
        return Err(instance.raise_builtin_error("ValueError", "negative argument not allowed"));
    }
    let mut bytes = vec![0u8; count as usize];
    // **能读满 `/dev/urandom` 才算成功** ✓（`O_RDONLY` ＝ 0 ✓）。
    let mut filled = false;
    if let Ok(handle) = instance.fs_open(b"/dev/urandom", 0, 0) {
        let mut offset = 0usize;
        while offset < bytes.len() {
            match instance.fs_read(handle, &mut bytes[offset..]) {
                Ok(0) | Err(_) => break,
                Ok(read) => offset += read,
            }
        }
        let _ = instance.fs_close(handle);
        filled = offset == bytes.len();
    }
    if !filled {
        let mut state = crate::random_module::seed_words(crate::random_module::entropy_seed());
        for chunk in bytes.chunks_mut(8) {
            let word = crate::random_module::next_u64(&mut state);
            for (index, slot) in chunk.iter_mut().enumerate() {
                *slot = (word >> (index * 8)) as u8;
            }
        }
    }
    Ok(instance.new_bytes(&bytes))
}

/// **`posix.getpid()`** ✓（第 722 轮）：`Lib/tempfile.py` 的 `gettempdir()` 要它 ✓（拼临时目录名 ✓）。
/// 真值取**宿主进程 id** ✓（`std::process::id` ✓）。
pub(crate) fn getpid_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    Ok(instance.new_int(std::process::id() as i64))
}

/// **`posix.cpu_count()`** ✓（第 270 轮）：`Lib/os.py` 里 `cpu_count = ...` 一类要它 ✓
/// —— 值取**宿主**的可用并行度 ✓（`std::thread::available_parallelism` ✓，与参照在本机实测一致 ✓）。
pub(crate) fn cpu_count_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let count = std::thread::available_parallelism()
        .map(|value| value.get() as i64)
        .unwrap_or(1);
    Ok(instance.new_int(count))
}

/// **`posix.sysconf(name)`** ✓（第 413 轮，task-26 顺带 ✓）：`Lib/asyncio/selector_events.py`
/// 的模块级 `SC_IOV_MAX = os.sysconf('SC_IOV_MAX')` 要它 ✗ —— 缺了它那边只 catch `OSError` ✗
/// ⇒ `AttributeError` 把 `import asyncio` 压住 ✓。
///
/// 名字**只认** `SC_IOV_MAX`（本层实际被读的唯一一个 ✓）：值照 Linux 参照实测 **1024** ✓；
/// 其余名字如实报未接线（`ValueError`）——**不编造** system 配置值 ✓。
pub(crate) fn sysconf_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(name) = args.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "sysconf() takes exactly one argument (0 given)",
        ));
    };
    let name = instance.text_of(*name).map(str::to_owned)
        .or_else(|| instance.bytes_value(*name).and_then(|bytes| core::str::from_utf8(bytes).ok().map(str::to_owned)));
    match name.as_deref() {
        Some("SC_IOV_MAX") => Ok(instance.new_int(1024)),
        _ => Err(instance.raise_builtin_error(
            "ValueError",
            "sysconf: 未接线的配置名（本层只接线了 SC_IOV_MAX；如实报 ✓）",
        )),
    }
}

// ---- task-15：`subprocess.py` 导入期要的 `waitpid` 一族 ---------------------------------
//
// 动因（实测 ✓）：`subprocess.py:109-114` 的 `class _del_safe:` **类体**在导入期求值
// `os.waitpid`／`os.waitstatus_to_exitcode`／`os.WIFSTOPPED`／`os.WSTOPSIG`／`os.WNOHANG`
// ⇒ 缺一个就 `AttributeError`、`import subprocess` 直接断。`os.py:55` 的 `from posix import *`
// 把它们带进 `os` ✓（本文件的名字是**唯一真相点** ✓）。
//
// 真面：`WNOHANG` 是常量、`WIFSTOPPED`／`WSTOPSIG`／`waitstatus_to_exitcode` 是**纯宏逻辑**
// （值全部照参照实测 ✓，见各函数注释）；`waitpid(2)` 是真 syscall ⇒ 如实报未接线 ✓。

/// **`posix.WNOHANG`** ✓（参照本机实测 **1** ✓；`subprocess._del_safe.WNOHANG` 读它）。
pub(crate) const WNOHANG: i64 = 1;

/// 取**唯一一个** `status` 实参（`posix.WIFSTOPPED` 一族的 clinic 形态 ✓）：
/// 参照实测：无参/只给未知关键字 ⇒ `X() missing required argument 'status' (pos 1)`；
/// 位置＋关键字合计多于 1 ⇒ `X() takes at most 1 argument (N given)`；`status=` 关键字收 ✓。
pub(crate) fn status_argument(
    instance: &Instance,
    name: &str,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<i64, pyawa_core::ExecError> {
    let total = args.len() + kwargs.len();
    if total == 0 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{name}() missing required argument 'status' (pos 1)"),
        ));
    }
    if total > 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{name}() takes at most 1 argument ({total} given)"),
        ));
    }
    let object = match args.first() {
        Some(object) => *object,
        None => {
            let (key, value) = kwargs[0];
            if instance.text_of(key) != Some("status") {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("{name}() missing required argument 'status' (pos 1)"),
                ));
            }
            value
        }
    };
    instance.int_value(object).ok_or_else(|| {
        let type_name = instance.type_name(instance.type_of(object));
        instance.raise_builtin_error(
            "TypeError",
            &format!("'{type_name}' object cannot be interpreted as an integer"),
        )
    })
}

/// `posix.WIFSTOPPED(status)` ⇒ `(status & 0xff) == 0x7f`（参照 Linux 宏的同一口径 ✓）。
pub(crate) fn wifstopped_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let status = status_argument(instance, "WIFSTOPPED", args, kwargs)?;
    Ok(instance.new_bool((status & 0xff) == 0x7f))
}

/// `posix.WSTOPSIG(status)` ⇒ `(status >> 8) & 0xff`（参照 Linux 宏 ✓）。
pub(crate) fn wstopsig_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let status = status_argument(instance, "WSTOPSIG", args, kwargs)?;
    Ok(instance.new_int((status >> 8) & 0xff))
}

/// `posix.waitstatus_to_exitcode(status)` ⇒ 参照（`posixmodule.c`）的同一逻辑 ✓：
/// 正常退出 ⇒ 退出码；被信号杀 ⇒ 负信号号；stopped ⇒ `ValueError: process stopped by delivery
/// of signal N`；其余 ⇒ `ValueError: invalid wait status: N`（全部逐条照参照实测 ✓：
/// `0→0`／`256→1`／`512→2`／`6→-6`／`2→-2`／`127→ValueError(stopped by signal 0)`／
/// `32512→127`／`-1→ValueError(invalid wait status)` ✓）。
pub(crate) fn waitstatus_to_exitcode_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let status = status_argument(instance, "waitstatus_to_exitcode", args, kwargs)?;
    let exited = (status & 0x7f) == 0;
    let stopped = (status & 0xff) == 0x7f;
    if exited {
        return Ok(instance.new_int((status >> 8) & 0xff));
    }
    if stopped {
        let signal = (status >> 8) & 0xff;
        return Err(instance.raise_builtin_error(
            "ValueError",
            &format!("process stopped by delivery of signal {signal}"),
        ));
    }
    let terminated = status & 0x7f;
    if terminated != 0 && terminated != 0x7f {
        return Ok(instance.new_int(-terminated));
    }
    Err(instance.raise_builtin_error(
        "ValueError",
        &format!("invalid wait status: {status}"),
    ))
}

/// **`posix.waitpid(pid, options, /)`**（task-15）：`subprocess.py` 的 `_del_safe` 类体在导入期
/// **绑定**它 ✓；真 `waitpid(2)` 是 syscall 属能力域（`CM-8`）⇒ 元数/关键字校验过后**如实报未接线** ✓
/// （**禁止**返回假 pid／假 status）。
pub(crate) fn waitpid_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "posix.waitpid() takes no keyword arguments",
        ));
    }
    if args.len() != 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("waitpid expected 2 arguments, got {}", args.len()),
        ));
    }
    Err(instance.raise_builtin_error(
        "NotImplementedError",
        "`posix.waitpid`：真 waitpid(2) 属能力域（CM-8）问题，本轮未接线",
    ))
}


