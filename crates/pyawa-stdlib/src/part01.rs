// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
#[cfg(not(windows))]
pub const PLATFORM: &str = "linux";
/// Windows 上 `sys.platform` 是 **`"win32"`**（见上一条）。
#[cfg(windows)]
pub const PLATFORM: &str = "win32";

/// **平台模块在模块表里的那一行**（`PLAN §12.20` W5）。
///
/// **一处实现、两个名字**：`posix_module::build` 是同一份实现（形状／函数面／`__all__` 全同）；
/// Windows 上以 **`nt`** 的名字注册 ⇒ `Lib/os.py` 走 `elif 'nt' in _names:` 分支
/// （`os.name == 'nt'`、`os.path is ntpath`、`sep == '\\'`）；**不注册 `posix`**
/// （参照 Windows 上也没有 `posix`）。非 Windows **逐字节不变**（仍注册 `posix`）。
#[cfg(not(windows))]
pub(crate) const PLATFORM_MODULE: (&str, ModuleBuilder) = (posix_module::NAME, posix_module::build);
/// Windows 版：模块名 `"nt"`，实现仍是 `posix_module::build`（见上一条与 [`build_nt`]）。
#[cfg(windows)]
pub(crate) const PLATFORM_MODULE: (&str, ModuleBuilder) = ("nt", build_nt);

/// **Windows 的 `nt` 模块**（`PLAN §12.20` W5）：`posix_module::build` 的同一份实现，只补
/// **`environ` 的 str 形状**（以及如实的 `__name__`）。
///
/// 为什么需要补 ✗：同一份 `posix_module` 的 `environ` 是 **bytes→bytes**（参照 POSIX 的
/// `posix.environ` 就是这个形状，见 `posix_module` 的 `_create_environ` 注释）；而 `Lib/os.py`
/// 的 **nt 分支**（`Lib/os.py:769-781`）对 `environ` 逐项调 `check_str`（`isinstance(value, str)`）
/// ⇒ 直接挂 bytes 会在 `import os` 时抛 `TypeError: str expected, not bytes`。
/// 参照 Windows 的 `nt.environ` 因此是 **str→str** ⇒ 这里只做**形状**转换，数据源仍是同一份
/// （`posix_module` 刚建好的那个 dict），不另读一次进程环境。
#[cfg(windows)]
pub(crate) fn build_nt(instance: &pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header> {
    let namespace = posix_module::build(instance);
    let name = instance.new_str("nt");
    instance.dict_set(namespace, "__name__", name);
    let source = instance
        .dict_get(namespace, "environ")
        .expect("`posix_module::build` 装好了 `environ`");
    let text_environ = instance.new_dict();
    if let Some(entries) = instance.dict_entries(source) {
        for (key, value) in entries {
            let as_text = |object| {
                instance
                    .bytes_value(object)
                    .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
                    .expect("`environ` 的键值都是 `bytes`")
            };
            let key_text = as_text(key);
            let value_text = as_text(value);
            let key_object = instance.new_str(&key_text);
            let value_object = instance.new_str(&value_text);
            instance.dict_insert_raw(text_environ, key_object, value_object);
        }
    }
    instance.dict_set(namespace, "environ", text_environ);
    namespace
}

/// **内建模块表**（`CM-14` 的组合根 ✓、**一处真相** ✓）。
///
/// `sys.builtin_module_names` **由它派生** ✓（第 403 轮）：先前两张表各写一份 ✗ ⇒ 新加 `_ast` 时
/// 只改了这里、没同步 `sys` 那张 ✗ ⇒ `_bootstrap._setup` 按旧表给 `_ast` 建了**非内建**的 spec ✓
/// ⇒ 上限诊断反而 **-1** ✗（这正是"表错一行，import 链就断"的又一例 ✓）。
pub(crate) const RUST_MODULES: &[(&str, ModuleBuilder)] = &[
        (imp_module::NAME, imp_module::build),
        // **`faulthandler`**（P3-38 S3e-2）：官方 `test_faulthandler`／`test_regrtest`／
        // `test_xxtestfuzz` 导入期就要它 ✓。
        (faulthandler_module::NAME, faulthandler_module::build),
        (atexit_module::NAME, atexit_module::build),
        (_typing_module::NAME, _typing_module::build),
        (ast_module::NAME, ast_module::build),
        (io_module::NAME, io_module::build),
        (warnings_module::NAME, warnings_module::build),
        // **平台模块**（`LIB/os.py` 的 `posix`／`nt` 底座）：Linux ⇒ `posix`；Windows ⇒ `nt`
        // （同一实现，见 [`PLATFORM_MODULE`]）。`sys.builtin_module_names` 由本表派生 ⇒ 自动
        // 跟着变（`Lib/os.py` 据此选分支 ✓）。
        PLATFORM_MODULE,
        (weakref_module::NAME, weakref_module::build),
        (thread_module::NAME, thread_module::build),
        (codecs_module::NAME, codecs_module::build),
        // **`_multibytecodec`／`_codecs_jp`**（task-6 ✓）：`Lib/encodings/cp932.py` 一族的底座
        // （`import _codecs_jp, codecs` ＋ `class IncrementalEncoder(mbc.MultibyteIncrementalEncoder, …)`）。
        (multibyte_module::NAME, multibyte_module::build),
        (codecs_jp_module::NAME, codecs_jp_module::build),
        // **`_codecs_cn`**（round 11 ✓）：`Lib/encodings/gb2312.py`／`gbk.py` 的底座
        // （同一个共享引擎；`gb18030`／`hz` 未落地，见模块头）。
        (codecs_cn_module::NAME, codecs_cn_module::build),
        // **`_codecs_tw`／`_codecs_kr`**（round 12 ✓）：`Lib/encodings/{big5,cp950}.py` 与
        // `{euc_kr,cp949,johab}.py` 的底座（同引擎；`euc_kr` 的 8 字节谚文走"吸收态长前缀"）。
        (codecs_tw_module::NAME, codecs_tw_module::build),
        (codecs_kr_module::NAME, codecs_kr_module::build),
        (collections_module::NAME, collections_module::build),
        (tokenize_module::NAME, tokenize_module::build),
        (math_module::NAME, math_module::build),
        (contextvars_module::NAME, contextvars_module::build),
        (itertools_module::NAME, itertools_module::build),
        (marshal_module::NAME, marshal_module::build),
        // **`_socket`**（`P3-29` 第一轮 ✓）：`Lib/socket.py` 的 `import _socket` ＋
        // `from _socket import *` ＋ `class socket(_socket.socket)` 的底座 ✓。
        // 常量/`has_ipv6`/类与异常面为真；I/O 函数面如实报 `NotImplementedError`（能力域未接 ✓）。
        (_socket_module::NAME, _socket_module::build),
        // **`_signal`**（task-13 ✓／§12.2 记账式最小面 ✓）：`Lib/signal.py` 的 `import _signal` ＋
        // `@_wraps(_signal.signal/getsignal)` 的底座 ✓；导出面收窄 ⇒ 四个可选包装不定义 ✓。
        // 常量是参照真值；`signal`／`getsignal`／`set_wakeup_fd` **只记账、不投递**（方案 A）⇒
        // `asyncio.run` 可初始化（`getsignal(2) is default_int_handler` 成立）——见模块头。
        (_signal_module::NAME, _signal_module::build),
        // **`_posixsubprocess`**（task-15 ✓）：`subprocess.py:106` 的
        // `from _posixsubprocess import fork_exec as _fork_exec`（只绑定 ✓）。
        // 名字/元数面为真；调用如实报 `NotImplementedError`（能力域未接 ✓）。
        (_posixsubprocess_module::NAME, _posixsubprocess_module::build),
        // **`select`**（task-15 辅助格 ✓）：`subprocess.py:121` 的 `import select` ＋
        // `Lib/selectors.py` 的 `SelectSelector` 回退（`_select = select.select` ✓）。
        // 导出面**刻意收窄**（`PIPE_BUF`＋`select`）——见模块头 ✓。
        (select_module::NAME, select_module::build),
        // **`array`**（task-18 ✓）：`multiprocessing/managers.py:50` 的
        // `reduction.register(array.array, reduce_array)` 在导入期读类型面 ✓。
        // 空数组薄载荷真做；元素存储如实报未接线（见模块头 ✓）。
        (array_module::NAME, array_module::build),
        (operator_module::NAME, operator_module::build),
        // **`_operator`**（第 406 轮 ✓）：`hmac.py` 的 `from _operator import _compare_digest` ✓
        // （参照里是 C 模块；按既有"再挂一个名字"的形态 ✓）。
        ("_operator", operator_module::build_underscore),
        (time_module::NAME, time_module::build),
        (binascii_module::NAME, binascii_module::build),
        // **`_random`**（第 722 轮 ✓）：`Lib/random.py` 直接 `class Random(_random.Random)` ✓
        // ⇒ 真类 ＋ `seed`／`random`／`getrandbits`／`getstate`／`setstate` ✓。
        (random_module::NAME, random_module::build),
        // **`_string`／`_struct` 占位**（第 722 轮 ✓）：`Lib/string/` 与 `Lib/struct.py` 是
        // **导入期只读名字**的模块 ✓（`string.Formatter` 与 `struct.pack` 都在**调用期**才用）
        // ⇒ 先按"名字齐、调用如实报未接线"落地 ✓，真实现随后按 `CM-8` 走能力域 ✓。
        ("_string", build_string_stub),
        (struct_module::NAME, struct_module::build),
        ("_opcode", build_opcode_module),
        // **`gc`**（`P3-37` 第一片，task-27 ✓）：官方套件 `gc` ×10 的导入闸，也是
        // `test.support` 的 `gc_collect()`／`disable_gc()`／`gc_threshold()` 的底座 ✓。
        // **最小诚实面**：能真做的真做、做不了的如实 `NotImplementedError`（见 `gc_module` 头）。
        (gc_module::NAME, gc_module::build),
        // **`unicodedata`**（round 19）：`_pyrepl` 一族（pdb/doctest）导入期要 `category`／`combining`／`east_asian_width`。
        (unicodedata_module::NAME, unicodedata_module::build),
        // **`_hashlib`**（round 20）：md5／sha1／sha256 纯 Rust 实现 + HASH 对象面。
        (_hashlib_module::NAME, _hashlib_module::build),
        // **`_blake2`**（round 20）：上游 `hashlib.py` 对 blake2 只走 builtin 路径 ⇒ 名字占位、真调用如实未实现。
        (_hashlib_module::BLAKE2_NAME, _hashlib_module::build_blake2),
        // **`pyexpat`**（`P3-37` 剩余，round 38）：`xml.etree`／`minidom`／`docxmlrpc` 在导入期要它；
        // 形状面 ＋ 诚实解析桩（真 expat 移植属独立评估）。`errors`／`model` 按参照是**子模块** ✓
        //（`sys.modules['pyexpat.errors']` 也要有键 ✓ ⇒ 三个名字都进模块表）。
        (pyexpat_module::NAME, pyexpat_module::build),
        (pyexpat_module::ERRORS_NAME, pyexpat_module::build_errors),
        (pyexpat_module::MODEL_NAME, pyexpat_module::build_model),
        // **`_csv`**（task-3 ✓）：`Lib/csv.py` 的 `from _csv import Error, reader, writer,
        // register_dialect, …` 的底座 ✓；`csv` 模块从此可 `import`（§12.3 的验收①）。
        (_csv_module::NAME, _csv_module::build),
];

/// 建模块命名空间的函数类型（模块表用 ✓）。
pub(crate) type ModuleBuilder = fn(&pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header>;

/// **`sys.builtin_module_names` 的唯一出处** ✓：模块表里的名字 ＋ 两个特殊项 ✓。
pub(crate) fn builtin_module_names() -> Vec<&'static str> {
    module_builders()
        .map(|(name, _)| *name)
        .chain(["builtins", "sys"])
        .collect()
}

/// **"名字齐、调用报未接线"的占位模块** ✓（第 194 轮，**一处真相** ✓）。
///
/// 给 `_io`／`_warnings` 这类**要先导入成功**、但**真实实现要按 `CM-8` 走能力域**的内建模块用 ✓：
/// 每个名字都注册成 native ✓，调用时**如实报未接线** ✗（不静默给假值 ✗）。
pub fn build_stub_module(
    instance: &pyawa_core::Instance,
    module_name: &str,
    names: &[&str],
    _note: &str,
) -> core::ptr::NonNull<pyawa_core::Header> {
    let namespace = instance.new_dict();
    for name in names {
        let ty = instance
            .type_named("builtin_function_or_method")
            .expect("builtin_function_or_method 在引导期已登记");
        let object = instance.alloc(pyawa_core::BuiltinFunctionObject::new(
            ty,
            Box::leak(name.to_string().into_boxed_str()),
            core::cell::Cell::new(stub_native),
        ));
        let native = object.into_raw().cast::<pyawa_core::Header>();
        instance.dict_set(namespace, name, native);
    }
    let exports = instance.new_list(names.iter().map(|name| instance.new_str(name)).collect());
    instance.dict_set(namespace, "__all__", exports);
    let name_object = instance.new_str(module_name);
    instance.dict_set(namespace, "__name__", name_object);
    namespace
}

/// 占位 native：调用即**如实报未接线** ✗。
pub(crate) fn stub_native(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    _args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    Err(instance.raise_builtin_error(
        "NotImplementedError",
        &String::from("该内建的真实现要按 CM-8 走能力域，随后接"),
    ))
}

/// **Windows-only C 模块的"最小导入面"**（`PLAN §12.24`，2026-11-17）。
///
/// 来源：W6 的 conformance Windows 收敛 —— `asyncio`／`concurrent.futures`／`code` 一族的
/// Windows 分支在导入期就要 `winreg`／`_winapi`／`msvcrt`／`_overlapped`；本层没有这些 C 模块
/// ⇒ 整条导入链 `ModuleNotFoundError`。**诚实桩**：名字齐、调用如实 `NotImplementedError`
/// （`CM-8`：不静默给假值）；真实注册表／重叠 I/O 语义另行立项（本单**不在内**）。
/// 真实现要按能力域接，随后接。
#[cfg(windows)]
pub(crate) const WINDOWS_STUB_MODULES: &[(&str, ModuleBuilder)] = &[
    ("winreg", build_winreg_stub),
    ("_winapi", build_winapi_stub),
    ("msvcrt", build_msvcrt_stub),
    ("_overlapped", build_overlapped_stub),
    ("_multiprocessing", build_multiprocessing_stub),
];
/// 非 Windows：没有这张表（`os`／`importlib` 的行为逐字节不变）。
#[cfg(not(windows))]
pub(crate) const WINDOWS_STUB_MODULES: &[(&str, ModuleBuilder)] = &[];

/// **模块表的唯一遍历口**（`CM-14` 一处真相）：Rust 侧模块 ＋ 平台专用桩。
pub(crate) fn module_builders() -> impl Iterator<Item = &'static (&'static str, ModuleBuilder)> {
    RUST_MODULES.iter().chain(WINDOWS_STUB_MODULES.iter())
}

/// `winreg` 的**导入期最小面**（真语义＝注册表 API，另行立项；调用如实报未接线）。
#[cfg(windows)]
pub(crate) fn build_winreg_stub(instance: &pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header> {
    let namespace = build_stub_module(
        instance,
        "winreg",
        &[
        "CloseKey",
        "ConnectRegistry",
        "CreateKey",
        "CreateKeyEx",
        "DeleteKey",
        "DeleteKeyEx",
        "DeleteValue",
        "EnumKey",
        "EnumValue",
        "ExpandEnvironmentStrings",
        "FlushKey",
        "LoadKey",
        "OpenKey",
        "OpenKeyEx",
        "QueryInfoKey",
        "QueryValue",
        "QueryValueEx",
        "SaveKey",
        "SetValue",
        "SetValueEx",
        ],
        "Windows 注册表：§12.24 最小导入面",
    );
    for (name, value) in [
        ("HKEY_CLASSES_ROOT", 2147483648i64),
        ("HKEY_CURRENT_USER", 2147483649i64),
        ("HKEY_LOCAL_MACHINE", 2147483650i64),
        ("HKEY_USERS", 2147483651i64),
        ("HKEY_PERFORMANCE_DATA", 2147483652i64),
        ("KEY_ALL_ACCESS", 983103i64),
        // 值类型（Win32 公开取值；`§12.24` 真实语义首批写读这些类型）。
        ("REG_NONE", 0i64),
        ("REG_SZ", 1i64),
        ("REG_EXPAND_SZ", 2i64),
        ("REG_BINARY", 3i64),
        ("REG_DWORD", 4i64),
        ("REG_DWORD_LITTLE_ENDIAN", 4i64),
        ("REG_DWORD_BIG_ENDIAN", 5i64),
        ("REG_LINK", 6i64),
        ("REG_MULTI_SZ", 7i64),
        ("REG_RESOURCE_LIST", 8i64),
        ("REG_FULL_RESOURCE_DESCRIPTOR", 9i64),
        ("REG_RESOURCE_REQUIREMENTS_LIST", 10i64),
        ("REG_QWORD", 11i64),
        ("REG_QWORD_LITTLE_ENDIAN", 11i64),
    ] {
        let object = instance.new_int(value);
        instance.dict_set(namespace, name, object);
    }
    namespace
}

/// `_winapi` 的**导入期最小面**：函数桩 ＋ **导入期被引用的 4 个常量**。
///
/// 常量清单来自 `Lib/` 的 AST 扫描（只统计模块级／类体，函数体不算）：
/// `asyncio/windows_events.py` 用 `NULL`／`INFINITE`；`multiprocessing/connection.py`
/// 用 `ERROR_BROKEN_PIPE`／`ERROR_NETNAME_DELETED`（Win32 取值，如实不编造）。
#[cfg(windows)]
pub(crate) fn build_winapi_stub(instance: &pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header> {
    // 名字清单来自 `Lib/` 的 **AST 全量扫描**（含导入期会求值的默认参数等；只列真实用到的）。
    // 常量取 Win32 公开值；函数一律诚实桩（调用 `NotImplementedError`）。
    // **故意不提供** `LCMapStringEx` 三件套：给了桩 `ntpath.normcase` 会走 C 路径并每次抛
    // `NotImplementedError` ⇒ 让 from-import 失败、走 ntpath 自带的纯 Python fallback。
    let namespace = build_stub_module(
        instance,
        "_winapi",
        &[
        "BatchedWaitForMultipleObjects",
        "CloseHandle",
        "ConnectNamedPipe",
        "CopyFile2",
        "CreateFile",
        "CreateFileMapping",
        "CreateNamedPipe",
        "CreatePipe",
        "CreateProcess",
        "DuplicateHandle",
        "GetCurrentProcess",
        "GetExitCodeProcess",
        "GetFileType",
        "GetLastError",
        "GetModuleFileName",
        "GetStdHandle",
        "MapViewOfFile",
        "NeedCurrentDirectoryForExePath",
        "OpenFileMapping",
        "OpenProcess",
        "PeekNamedPipe",
        "ReadFile",
        "SetNamedPipeHandleState",
        "TerminateProcess",
        "UnmapViewOfFile",
        "VirtualQuerySize",
        "WaitForMultipleObjects",
        "WaitForSingleObject",
        "WaitNamedPipe",
        "WriteFile",
        "_mimetypes_read_windows_registry",
        ],
        "Win32 API：§12.24 最小导入面（未接调用如实 NotImplementedError）",
    );
    for (name, value) in [
        ("NULL", 0i64),
        ("INFINITE", -1i64),
        ("INVALID_HANDLE_VALUE", -1i64),
        ("STILL_ACTIVE", 259i64),
        ("ERROR_ACCESS_DENIED", 5i64),
        ("ERROR_ALREADY_EXISTS", 183i64),
        ("ERROR_BROKEN_PIPE", 109i64),
        ("ERROR_IO_PENDING", 997i64),
        ("ERROR_MORE_DATA", 234i64),
        ("ERROR_NETNAME_DELETED", 64i64),
        ("ERROR_NO_DATA", 232i64),
        ("ERROR_OPERATION_ABORTED", 995i64),
        ("ERROR_PIPE_BUSY", 231i64),
        ("ERROR_PRIVILEGE_NOT_HELD", 1314i64),
        ("ERROR_SEM_TIMEOUT", 121i64),
        ("COPY_FILE_ALLOW_DECRYPTED_DESTINATION", 8i64),
        ("COPY_FILE_COPY_SYMLINK", 2048i64),
        ("DUPLICATE_CLOSE_SOURCE", 1i64),
        ("DUPLICATE_SAME_ACCESS", 2i64),
        ("FILE_FLAG_FIRST_PIPE_INSTANCE", 524288i64),
        ("FILE_FLAG_OVERLAPPED", 1073741824i64),
        ("FILE_GENERIC_READ", 1179785i64),
        ("FILE_GENERIC_WRITE", 1179926i64),
        ("FILE_MAP_READ", 4i64),
        ("FILE_TYPE_CHAR", 2i64),
        ("GENERIC_READ", 2147483648i64),
        ("GENERIC_WRITE", 1073741824i64),
        ("NMPWAIT_WAIT_FOREVER", 4294967295i64),
        ("OPEN_EXISTING", 3i64),
        ("PAGE_READWRITE", 4i64),
        ("PIPE_ACCESS_DUPLEX", 3i64),
        ("PIPE_ACCESS_INBOUND", 1i64),
        ("PIPE_READMODE_MESSAGE", 2i64),
        ("PIPE_TYPE_MESSAGE", 4i64),
        ("PIPE_UNLIMITED_INSTANCES", 255i64),
        ("PIPE_WAIT", 0i64),
        ("PROCESS_DUP_HANDLE", 64i64),
        ("CREATE_NEW_CONSOLE", 16i64),
        ("CREATE_NEW_PROCESS_GROUP", 512i64),
        ("STD_INPUT_HANDLE", -10i64),
        ("STD_OUTPUT_HANDLE", -11i64),
        ("STD_ERROR_HANDLE", -12i64),
        ("SW_HIDE", 0i64),
        ("STARTF_USESTDHANDLES", 256i64),
        ("STARTF_USESHOWWINDOW", 1i64),
        ("STARTF_FORCEONFEEDBACK", 64i64),
        ("STARTF_FORCEOFFFEEDBACK", 128i64),
        ("ABOVE_NORMAL_PRIORITY_CLASS", 32768i64),
        ("BELOW_NORMAL_PRIORITY_CLASS", 16384i64),
        ("HIGH_PRIORITY_CLASS", 128i64),
        ("IDLE_PRIORITY_CLASS", 64i64),
        ("NORMAL_PRIORITY_CLASS", 32i64),
        ("REALTIME_PRIORITY_CLASS", 256i64),
        ("CREATE_NO_WINDOW", 134217728i64),
        ("DETACHED_PROCESS", 8i64),
        ("CREATE_DEFAULT_ERROR_MODE", 67108864i64),
        ("CREATE_BREAKAWAY_FROM_JOB", 16777216i64),
        ("WAIT_OBJECT_0", 0i64),
        ("WAIT_ABANDONED_0", 128i64),
        ("WAIT_TIMEOUT", 258i64),
        ("SYNCHRONIZE", 1048576i64),
    ] {
        let object = instance.new_int(value);
        instance.dict_set(namespace, name, object);
    }
    namespace
}

/// `msvcrt` 的**导入期最小面**（C 运行时控制台／fd 函数；调用如实报未接线）。
#[cfg(windows)]
pub(crate) fn build_msvcrt_stub(instance: &pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header> {
    let namespace = build_stub_module(
        instance,
        "msvcrt",
        &[
        "CrtSetReportFile",
        "CrtSetReportMode",
        "GetErrorMode",
        "SetErrorMode",
        "get_osfhandle",
        "open_osfhandle",
        "heapmin",
        "kbhit",
        "locking",
        "setmode",
        ],
        "MSVCRT 控制台／fd：§12.24 最小导入面",
    );
    for (name, value) in [
        ("CRTDBG_FILE_STDERR", 3i64),
        ("CRTDBG_MODE_FILE", 2i64),
        ("CRT_ASSERT", 2i64),
        ("CRT_ERROR", 3i64),
        ("CRT_WARN", 0i64),
        ("SEM_FAILCRITICALERRORS", 1i64),
        ("SEM_NOALIGNMENTFAULTEXCEPT", 4i64),
        ("SEM_NOGPFAULTERRORBOX", 2i64),
        ("SEM_NOOPENFILEERRORBOX", 32768i64),
    ] {
        let object = instance.new_int(value);
        instance.dict_set(namespace, name, object);
    }
    namespace
}

/// `_overlapped` 的**导入期最小面**（重叠 I/O；调用如实报未接线）。
#[cfg(windows)]
pub(crate) fn build_overlapped_stub(instance: &pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header> {
    let namespace = build_stub_module(
        instance,
        "_overlapped",
        &[
        "BindLocal",
        "ConnectPipe",
        "CreateEvent",
        "CreateIoCompletionPort",
        "GetQueuedCompletionStatus",
        "Overlapped",
        "RegisterWaitWithQueue",
        "SetEvent",
        "UnregisterWait",
        "UnregisterWaitEx",
        "WSAConnect",
        ],
        "重叠 I/O：§12.24 最小导入面",
    );
    for (name, value) in [
        ("ERROR_IO_PENDING", 997i64),
        ("ERROR_NETNAME_DELETED", 64i64),
        ("ERROR_OPERATION_ABORTED", 995i64),
        ("ERROR_PIPE_BUSY", 231i64),
        ("ERROR_PORT_UNREACHABLE", 1234i64),
        ("INVALID_HANDLE_VALUE", -1i64),
        ("SO_UPDATE_ACCEPT_CONTEXT", 28683i64),
        ("SO_UPDATE_CONNECT_CONTEXT", 28688i64),
    ] {
        let object = instance.new_int(value);
        instance.dict_set(namespace, name, object);
    }
    namespace
}

/// `_multiprocessing` 的**导入期最小面**（AST：`SemLock`／`sem_unlink` 的 from-import，
/// 以及 `closesocket`／`recv`／`send` 的属性访问；真语义＝Windows 上的共享内存／信号量，另行立项）。
#[cfg(windows)]
pub(crate) fn build_multiprocessing_stub(
    instance: &pyawa_core::Instance,
) -> core::ptr::NonNull<pyawa_core::Header> {
    build_stub_module(
        instance,
        "_multiprocessing",
        &["SemLock", "sem_unlink", "closesocket", "recv", "send"],
        "multiprocessing：§12.24 最小导入面",
    )
}

/// **`_string` 占位**（第 722 轮 ✓）：`Lib/string/__init__.py` 导入期只 `import _string` ✓，
/// `string.Formatter` 的方法**调用期**才用它 ✓ ⇒ 名字齐、调用**如实报未接线** ✓（不静默给假值 ✓）。
/// 名字取自同版本参照 `dir(_string)` ✓（只有两个 ✓）。
pub(crate) fn build_string_stub(instance: &pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header> {
    build_stub_module(
        instance,
        "_string",
        &["formatter_field_name_split", "formatter_parser"],
        "string.Formatter 的真实现随后接",
    )
}

/// **`_opcode` 模块**（第 723 轮 ✓）：`Lib/opcode.py` 在**导入期**要用它一大片面 ✓
/// —— `has_arg`／`has_const`／`has_name`／`has_jump`／`has_free`／`has_local`／`has_exc`（收**编号** ✓）、
/// `get_intrinsic1_descs`／`get_intrinsic2_descs`／`get_special_method_names`／`get_nb_ops`
/// （`opcode.py:28-44` ✓），以及 `Lib/dis.py:22` 的 `get_executor` ✓。
///
/// **一处真相** ✓：全部转发到 `pyawa-core` 的 [`pyawa_core::opcode`]／`opcode_metadata`
/// 表（`BC-30`／`BC-37`／`BC-38` 的**数值唯一出处** ✓），本层不另造表 ✓。
/// **如实偏差** ✗：只有 `get_executor`（JIT 执行器）**调用即报未接线** ✓ —— 它在 `dis()` 一族里
/// 走**运行期**才用 ✓，故 `import opcode`／`import dis` 不受影响 ✓。
/// **`_opcode.is_valid(op)`**（`P3-42`）：`op` 是不是本指令集里**有效**的编号（bool）✓。
///
/// 口径照本机 CPython 3.14.4 实测：`0..=266` 有效，但 **121–127**（预留）与 **212–233**
/// （do-not-use／instrumented 下界之前的一批）无效；负数／`> 266` 无效。
/// 指令集基线归 `BC-30`（数值不在这里另立一份名单 ✓）。
pub(crate) fn is_valid_native(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    let value = args
        .first()
        .and_then(|object| instance.int_of(*object))
        .and_then(|integer| integer.to_i64())
        .unwrap_or(-1);
    let valid =
        (0..=266).contains(&value) && !(121..=127).contains(&value) && !(212..=233).contains(&value);
    Ok(instance.new_bool(valid))
}

pub(crate) fn build_opcode_module(instance: &pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header> {
    let namespace = instance.new_dict();
    let method_type = instance
        .type_named("builtin_function_or_method")
        .expect("builtin_function_or_method 在引导期已登记");
    let handlers: [(&str, pyawa_core::NativeFn); 13] = [
        ("has_arg", has_arg_native as pyawa_core::NativeFn),
        ("has_const", has_const_native as pyawa_core::NativeFn),
        ("has_name", has_name_native as pyawa_core::NativeFn),
        ("has_jump", has_jump_native as pyawa_core::NativeFn),
        ("has_free", has_free_native as pyawa_core::NativeFn),
        ("has_local", has_local_native as pyawa_core::NativeFn),
        ("has_exc", has_exc_native as pyawa_core::NativeFn),
        ("get_intrinsic1_descs", get_intrinsic1_descs_native as pyawa_core::NativeFn),
        ("get_intrinsic2_descs", get_intrinsic2_descs_native as pyawa_core::NativeFn),
        ("get_special_method_names", get_special_method_names_native as pyawa_core::NativeFn),
        ("get_nb_ops", get_nb_ops_native as pyawa_core::NativeFn),
        ("stack_effect", stack_effect_native as pyawa_core::NativeFn),
        // **`P3-42`**：`_opcode.is_valid(op)`（`test__opcode` 直接调它）✓。
        ("is_valid", is_valid_native as pyawa_core::NativeFn),
    ];
    for (name, handler) in handlers {
        let object = instance.alloc(pyawa_core::BuiltinFunctionObject::new(
            method_type,
            Box::leak(name.to_string().into_boxed_str()),
            core::cell::Cell::new(handler),
        ));
        let native = object.into_raw().cast::<pyawa_core::Header>();
        instance.dict_set(namespace, name, native);
    }
    let object = instance.alloc(pyawa_core::BuiltinFunctionObject::new(
        method_type,
        "get_executor",
        core::cell::Cell::new(get_executor_native),
    ));
    let native = object.into_raw().cast::<pyawa_core::Header>();
    instance.dict_set(namespace, "get_executor", native);
    let exports = instance.new_list(
        [
            "has_arg", "has_const", "has_name", "has_jump", "has_free", "has_local",
            "has_exc", "get_intrinsic1_descs", "get_intrinsic2_descs",
            "get_special_method_names", "get_nb_ops", "stack_effect", "get_executor",
            "is_valid",
        ]
        .iter()
        .map(|name| instance.new_str(name))
        .collect(),
    );
    instance.dict_set(namespace, "__all__", exports);
    // **`__name__` 必须有** ✗（第 723 轮实测）：`importlib._bootstrap._setup` 会遍历 `sys.modules`、
    // 逐个读内建模块的 `__name__` ✓ ⇒ 缺它当场 `AttributeError` ⇒ **`import importlib` 全挂** ✗
    //（实测：`_opcode` 进 `RUST_MODULES` 后 importlib 一族 7 个 ＋ `profile` 共 **8** 个模块转红 ✗）。
    // **特化开关**（round 240）：参照的 `_opcode.ENABLE_SPECIALIZATION`／`..._FT` 是编译期常量；
    // 本层**不做** CPython 式特化（`BC-32`）⇒ 两者都给 `0` ✓ ⇒ `test.support.requires_specialization`
    // 的那批测试会被**跳过**（而不是 `AttributeError` 让整档导入失败 ✓，`test_dis` 正卡这 ✓）。
    for flag in ["ENABLE_SPECIALIZATION", "ENABLE_SPECIALIZATION_FT"] {
        let value = instance.new_int(0);
        instance.dict_set(namespace, flag, value);
    }
    instance.dict_set(namespace, "__name__", instance.new_str("_opcode"));
    instance.dict_set(
        namespace,
        "__doc__",
        instance.new_str("Pyawa 的 _opcode 面（BC-30／BC-37 的表转发）"),
    );
    namespace
}

/// `_opcode.has_*(编号)` ✓：收的是 **opcode 编号**（`opcode.py:28` 迭代的是 `opmap.values()` ✓）
/// —— 先前按**名字**查表 ⇒ 静默给 `False` ✗，这里按 `pyawa-core` 的标志表判 ✓。
pub(crate) fn opcode_flag(
    instance: &pyawa_core::Instance,
    args: &[core::ptr::NonNull<pyawa_core::Header>],
    predicate: fn(u16) -> bool,
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    let flag = args
        .first()
        .and_then(|value| instance.int_of(*value))
        .and_then(|value| value.to_i64())
        .and_then(|value| u16::try_from(value).ok())
        .map(predicate)
        .unwrap_or(false);
    Ok(instance.new_bool(flag))
}

macro_rules! opcode_flag_native {
    ($name:ident, $predicate:path) => {
        fn $name(
            instance: &pyawa_core::Instance,
            _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
            args: &[core::ptr::NonNull<pyawa_core::Header>],
            _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
        ) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
            opcode_flag(instance, args, $predicate)
        }
    };
}

opcode_flag_native!(has_arg_native, pyawa_core::opcode::has_arg);
opcode_flag_native!(has_const_native, pyawa_core::opcode::has_const);
opcode_flag_native!(has_name_native, pyawa_core::opcode::has_name);
opcode_flag_native!(has_jump_native, pyawa_core::opcode::has_jump);
opcode_flag_native!(has_free_native, pyawa_core::opcode::has_free);
opcode_flag_native!(has_local_native, pyawa_core::opcode::has_local);
opcode_flag_native!(has_exc_native, pyawa_core::opcode::has_exc);

/// 把一串 `&'static str` 变成 `list[str]`（**新引用** ✓）。
pub(crate) fn new_str_list(
    instance: &pyawa_core::Instance,
    items: &[&'static str],
) -> core::ptr::NonNull<pyawa_core::Header> {
    instance.new_list(items.iter().map(|item| instance.new_str(item)).collect())
}

pub(crate) fn get_intrinsic1_descs_native(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    _args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    Ok(new_str_list(instance, pyawa_core::opcode::get_intrinsic1_descs()))
}

pub(crate) fn get_intrinsic2_descs_native(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    _args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    Ok(new_str_list(instance, pyawa_core::opcode::get_intrinsic2_descs()))
}

pub(crate) fn get_special_method_names_native(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    _args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    Ok(new_str_list(instance, pyawa_core::opcode::get_special_method_names()))
}

/// `_opcode.get_nb_ops()` ⇒ `[(名字, 符号), …]` ✓（与参照实测逐项一致 ✓：
/// `[('NB_ADD', '+'), ('NB_AND', '&')]` ✓）。
pub(crate) fn get_nb_ops_native(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    _args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    let items: Vec<core::ptr::NonNull<pyawa_core::Header>> = pyawa_core::opcode::get_nb_ops()
        .iter()
        .map(|(name, symbol)| {
            let pair = vec![instance.new_str(name), instance.new_str(symbol)];
            instance.new_tuple(pair)
        })
        .collect();
    Ok(instance.new_list(items))
}

/// `_opcode.stack_effect(op, oparg=None, jump=None)` ✓：转发到 `pyawa-core` 的同一张栈效应表 ✓。
pub(crate) fn stack_effect_native(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    let opcode = args
        .first()
        .and_then(|value| instance.int_of(*value))
        .and_then(|value| value.to_i64())
        .and_then(|value| u16::try_from(value).ok());
    let oparg = args.get(1).and_then(|value| instance.int_of(*value)).and_then(|value| value.to_i64());
    let jump = args.get(2).map(|value| instance.truth_of(*value));
    let Some(opcode) = opcode else {
        return Err(instance.raise_builtin_error("TypeError", "stack_effect: 第一个实参要是 opcode 编号"));
    };
    match pyawa_core::opcode::stack_effect(opcode, oparg, jump) {
        Ok(effect) => Ok(instance.new_int(effect as i64)),
        Err(_) => Err(instance.raise_builtin_error("ValueError", "stack_effect: 未知 opcode")),
    }
}

/// `_opcode.get_executor(code, offset=None)` ⇒ **如实报未接线** ✓（JIT 执行器；运行期才用 ✓）。
pub(crate) fn get_executor_native(
    _instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    _args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    Err(pyawa_core::ExecError::Unsupported {
        opcode: 0,
        what: "_opcode.get_executor：JIT 执行器未接线",
    })
}

/// 按**真实入口**之外的场合改写 `sys.path`（语料 harness 用 ✓：把语料目录放进去 ✓）。
///
/// 从模块表里找 `sys` **模块对象**，再取它的名字空间改 `path` ✓（与 `install` 同一条口径 ✓）。

pub(crate) fn native_fn(
    instance: &pyawa_core::Instance,
    name: &'static str,
    handler: pyawa_core::NativeFn,
) -> core::ptr::NonNull<pyawa_core::Header> {
    let ty = instance.type_named("builtin_function_or_method").expect("引导期已登记");
    instance
        .alloc(pyawa_core::BuiltinFunctionObject::new(
            ty,
            Box::leak(name.to_string().into_boxed_str()),
            core::cell::Cell::new(handler),
        ))
        .into_raw()
        .cast::<pyawa_core::Header>()
}

/// **按 Python 侧被证明干净的造法**造模块型对象 ✓（第 236 轮 ✓）：调 `module` 类型对象
/// （`types.ModuleType("x")` 同一条路 ✓），而不是手工挂名字空间 ✗。
pub(crate) fn module_like(
    instance: &pyawa_core::Instance,
    name: &str,
) -> Option<core::ptr::NonNull<pyawa_core::Header>> {
    let ty = instance.type_named("module")?.cast::<pyawa_core::Header>();
    pyawa_core::call_value(instance, ty, &[instance.new_str(name)], &[]).ok()
}

pub(crate) fn set_field(
    instance: &pyawa_core::Instance,
    object: core::ptr::NonNull<pyawa_core::Header>,
    name: &str,
    value: core::ptr::NonNull<pyawa_core::Header>,
) {
    let _ = pyawa_core::executor::protocol::instance_attribute_set(instance, object, name, value, 0);
}

/// loader 的 `create_module`：没有特别的模块类型 ⇒ 返回 `None` ✓（`_bootstrap` 自己会造 ✓）。
pub(crate) fn loader_create(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    _args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    Ok(instance.retain(instance.singletons().none()))
}

