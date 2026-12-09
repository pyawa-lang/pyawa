//! Pyawa 的 C 层模块实现：从 Python 看到的 API 与语义。
//!
//! 逐模块合约归属 `docs/SPEC-c-modules.md`（`CM-`），见本 crate 的 `README.md`。
//!
//! **指令表的数据与纯函数归属 `pyawa-core`**（`BC-38` 的依赖边裁决：指令集是 VM 的一部分）。
//! 本 crate 只做 Python 层包装，见 [`opcode`]。

#![forbid(unsafe_code)]

use pyawa_core::AttributeObject;

pub mod _io_module;
pub mod binascii_module;
pub mod builtins_module;
pub mod errno_map;
pub mod errno_module;
/// `operator`（契约 `docs/SPEC-c-modules.md` §5.2.7；本层第一刀：`eq`／`ne`／`is_`／`is_not`／`truth`／`not_`）
pub mod operator_module;
pub mod opcode;
/// `_random`（第 722 轮；`Lib/random.py` 的原生基类 —— xoshiro256\*\*，差异见模块头）
pub mod random_module;
/// `sys`（不依赖能力域的部分；契约 `docs/SPEC-c-modules.md` §5.2.3）
pub mod _sre_module;
pub mod _typing_module;
pub mod atexit_module;
pub mod sys_module;

/// `itertools`（契约 `docs/SPEC-c-modules.md` §5.2.6；本层已落地 **18** 个：`count`／`repeat`／
/// `islice`／`chain`／`takewhile`／`dropwhile`／`filterfalse`／`accumulate`／`starmap`／`cycle`／
/// `pairwise`／`batched`／`zip_longest`／`compress`／`combinations`／`permutations`／
/// `combinations_with_replacement`／`product`；参照 20 个公开名，剩 `groupby`／`tee`／
/// `chain.from_iterable`）
pub mod itertools_module;
pub mod marshal_module;

/// `_imp`（契约 `docs/SPEC-c-modules.md` §5.2.4；本层落地 `pyc_magic_number_token` 与 `is_builtin`，
/// 其余逐条记在 §5.2.4 的"未落地"）
pub mod imp_module;
/// `_ast`（契约归属见 `docs/SPEC-c-modules.md`；本层=**名字齐、调用报未接线**）
pub mod ast_module;
/// **`_socket`**（`P3-29` socket 战役第一轮）：常量/`has_ipv6`/类与异常面为真；
/// 一切 I/O 函数面如实报 `NotImplementedError`（能力域 `CM-8` 未接）——见模块头。
pub mod _socket_module;
/// `_socket` 的整型常量表（`CM-20`：Linux／macOS 各一臂；由 `tools/gen_socket_constants.py`
/// 探测参照实现生成 ⇒ **禁止**手改）。
pub(crate) mod _socket_constants;
/// **`pyexpat`**（`P3-37` 剩余，round 38）：形状面 ＋ 诚实解析桩（整块 expat C 扩展未移植）。
pub mod pyexpat_module;
/// **`_signal`**（task-13／§12.2）：`import signal` 的导入闸（asyncio 族的第一道 C 模块闸）。
/// 导出面收窄（常量 ＋ `signal`／`getsignal`／`default_int_handler`／`set_wakeup_fd`）；
/// **记账式**（只记录、不投递；§12.2 方案 A）——见模块头与 `docs/SPEC-c-modules.md` §5.2.11。
pub mod _signal_module;
/// **`_posixsubprocess`**（task-15）：`import subprocess` 的第一道 C 模块闸（`fork_exec` 只绑定、
/// 不调用 ✓）；调用如实报 `NotImplementedError`（能力域 `CM-8` 未接）——见模块头。
pub mod _posixsubprocess_module;
/// **`select`**（task-15 辅助格）：`import subprocess`／`Lib/selectors.py` 的最小面——
/// 只导 `PIPE_BUF`＋`select`（**刻意收窄**，见模块头）；`select.select` 调用如实报未接线。
pub mod select_module;
/// **`array`**（task-18）：`import multiprocessing` 的下一道 C 模块闸。**薄载荷真做**——
/// `typecodes`／`array` 类型与空数组构造/`typecode`/`itemsize`/`len`/`repr`/`tobytes`/`tolist`
/// 语义照参照；元素存储未接线（如实报错，见模块头）。
pub mod array_module;
pub mod io_module;
pub mod warnings_module;
/// **`gc`**（`P3-37` 第一片，task-27）：**最小诚实面**——`collect`／`enable`／`disable`／阈值
/// 是真实现（阈值即 core 的自动回收开关），`get_objects`／`get_referrers` 等如实
/// `NotImplementedError`（见模块头与挂账）。
pub mod gc_module;
/// **`faulthandler`**（P3-38 S3e-2）：最小诚实面（状态/`dump_traceback` 真实现，信号/定时器/崩溃钩子如实未接）。
pub mod faulthandler_module;

/// **`sys.platform` 的值** ✓（第 194 轮）：本 crate 不碰平台（`CX-4` ✓）⇒ 先给常量 ✓，
/// 真值应由平台集中点（`pyawa-runtime` ✓）注入 ✓ —— 已登记 ✓。
///
/// **Windows（`PLAN §12.20` W5）**：CPython 在 Windows 上报 `"win32"` ✓（`Lib/os.py` 与
/// `Lib/importlib` 一族按它选分支）⇒ 同一判据 `cfg!(windows)`（**不是**平台接口，`CX-4` ✓；
/// 同 [`sys_module::byteorder`] 的既有手法 ✓）。非 Windows 逐字节不变（仍是 `"linux"`）。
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
const PLATFORM_MODULE: (&str, ModuleBuilder) = (posix_module::NAME, posix_module::build);
/// Windows 版：模块名 `"nt"`，实现仍是 `posix_module::build`（见上一条与 [`build_nt`]）。
#[cfg(windows)]
const PLATFORM_MODULE: (&str, ModuleBuilder) = ("nt", build_nt);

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
fn build_nt(instance: &pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header> {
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
fn stub_native(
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
const WINDOWS_STUB_MODULES: &[(&str, ModuleBuilder)] = &[
    ("winreg", build_winreg_stub),
    ("_winapi", build_winapi_stub),
    ("msvcrt", build_msvcrt_stub),
    ("_overlapped", build_overlapped_stub),
    ("_multiprocessing", build_multiprocessing_stub),
];
/// 非 Windows：没有这张表（`os`／`importlib` 的行为逐字节不变）。
#[cfg(not(windows))]
const WINDOWS_STUB_MODULES: &[(&str, ModuleBuilder)] = &[];

/// **模块表的唯一遍历口**（`CM-14` 一处真相）：Rust 侧模块 ＋ 平台专用桩。
fn module_builders() -> impl Iterator<Item = &'static (&'static str, ModuleBuilder)> {
    RUST_MODULES.iter().chain(WINDOWS_STUB_MODULES.iter())
}

/// `winreg` 的**导入期最小面**（真语义＝注册表 API，另行立项；调用如实报未接线）。
#[cfg(windows)]
fn build_winreg_stub(instance: &pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header> {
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
fn build_winapi_stub(instance: &pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header> {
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
fn build_msvcrt_stub(instance: &pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header> {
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
fn build_overlapped_stub(instance: &pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header> {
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
fn build_multiprocessing_stub(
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
fn build_string_stub(instance: &pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header> {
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
fn is_valid_native(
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

fn build_opcode_module(instance: &pyawa_core::Instance) -> core::ptr::NonNull<pyawa_core::Header> {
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
fn opcode_flag(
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
fn new_str_list(
    instance: &pyawa_core::Instance,
    items: &[&'static str],
) -> core::ptr::NonNull<pyawa_core::Header> {
    instance.new_list(items.iter().map(|item| instance.new_str(item)).collect())
}

fn get_intrinsic1_descs_native(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    _args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    Ok(new_str_list(instance, pyawa_core::opcode::get_intrinsic1_descs()))
}

fn get_intrinsic2_descs_native(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    _args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    Ok(new_str_list(instance, pyawa_core::opcode::get_intrinsic2_descs()))
}

fn get_special_method_names_native(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    _args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    Ok(new_str_list(instance, pyawa_core::opcode::get_special_method_names()))
}

/// `_opcode.get_nb_ops()` ⇒ `[(名字, 符号), …]` ✓（与参照实测逐项一致 ✓：
/// `[('NB_ADD', '+'), ('NB_AND', '&')]` ✓）。
fn get_nb_ops_native(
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
fn stack_effect_native(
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
fn get_executor_native(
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

pub mod struct_module;
pub mod posix_module;
pub mod weakref_module;
pub mod thread_module;
mod time_module;
pub mod codecs_module;
/// **`_multibytecodec`**（task-6 ✓）：CJK 多字节 `_codecs_*` 族的共享引擎（`MultibyteCodec`
/// ＋ 增量编解码器 ＋ 流包装基类）。数据生成路径与缺口见模块头；本族已落 `_codecs_jp`。
pub mod multibyte_module;
/// **`_codecs_jp`**（task-6 ✓）：`Lib/encodings/cp932.py` 一族的 `getcodec` 底座。
pub mod codecs_jp_module;
/// **`_codecs_cn`**（task-9 ✓）：`Lib/encodings/gb2312.py`／`gbk.py` 的 `getcodec` 底座。
pub mod codecs_cn_module;
/// **`_codecs_tw`**（task-14 ✓）：`Lib/encodings/big5.py`／`cp950.py` 的 `getcodec` 底座。
pub mod codecs_tw_module;
/// **`_codecs_kr`**（task-14 ✓）：`Lib/encodings/euc_kr.py`／`cp949.py`／`johab.py` 的 `getcodec` 底座。
pub mod codecs_kr_module;
pub mod math_module;
pub mod contextvars_module;
pub mod collections_module;
/// **`_tokenize`** ✓（task-19 ✓）：`Lib/tokenize.py` 的词法底层 ✓。
pub mod tokenize_module;
pub mod unicode_tables;
/// **规范化组合表**（round 107；`tools/gen_unicode_normalization.py` 生成 ✓）。
pub mod unicode_composition;
/// **`_hashlib`**（round 20）：纯 Rust md5／sha1／sha256 的最小诚实面（`Lib/hashlib.py` 的底座）。
pub mod _hashlib_module;
/// **`_csv`**（task-3，`PLAN-milestones.md` §12.3）：`Lib/csv.py` 的 C 底座 —— 读／写回环、
/// 方言注册表与 `Dialect` 校验；语义照参照本机 CPython 3.14.4 的 `Modules/_csv.c`。
pub mod _csv_module;
/// **`unicodedata`**（round 19）：最小诚实面；数据复用 `unicode_tables`（pdb/doctest 的闸）。
pub mod unicodedata_module;

/// 按**真实入口**之外的场合改写 `sys.path`（语料 harness 用 ✓：把语料目录放进去 ✓）。
///
/// 从模块表里找 `sys` **模块对象**，再取它的名字空间改 `path` ✓（与 `install` 同一条口径 ✓）。

fn native_fn(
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
fn module_like(
    instance: &pyawa_core::Instance,
    name: &str,
) -> Option<core::ptr::NonNull<pyawa_core::Header>> {
    let ty = instance.type_named("module")?.cast::<pyawa_core::Header>();
    pyawa_core::call_value(instance, ty, &[instance.new_str(name)], &[]).ok()
}

fn set_field(
    instance: &pyawa_core::Instance,
    object: core::ptr::NonNull<pyawa_core::Header>,
    name: &str,
    value: core::ptr::NonNull<pyawa_core::Header>,
) {
    let _ = pyawa_core::executor::protocol::instance_attribute_set(instance, object, name, value, 0);
}

/// loader 的 `create_module`：没有特别的模块类型 ⇒ 返回 `None` ✓（`_bootstrap` 自己会造 ✓）。
fn loader_create(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    _args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    Ok(instance.retain(instance.singletons().none()))
}

/// loader 的 `exec_module`：把源码装进 `_bootstrap` 给的那个模块的名字空间 ✓（`IM-31` 的 loader 半 ✓）。
fn loader_exec(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    args: &[core::ptr::NonNull<pyawa_core::Header>],
    kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    // **`exec_module(module)` 的实参**：importlib 可能把模块按**位置**交（`exec_module(self, module)` ✓）
    // 也可能按**关键字** `module=` 交（`_bootstrap` 的 `_load_unlocked` 两种写法都有 ✓）——
    // 先前只认位置实参 ✗ ⇒ 拿到 `None`/错对象 ⇒ 模块体**静默不执行** ✗（round 102 实测：
    // fresh 导入的 `xml.etree.ElementTree` 只剩 4 个 importlib 属性、`register_namespace` 全缺 ✓）。
    let module = args
        .first()
        .copied()
        .or_else(|| {
            kwargs.iter().find_map(|(key, value)| {
                instance
                    .text_of(*key)
                    .filter(|text| *text == "module")
                    .map(|_| *value)
            })
        });
    let Some(module) = module else {
        return Ok(instance.retain(instance.singletons().none()));
    };
    let Some(namespace) = pyawa_core::mounted_instance_dict(instance, module) else {
        return Err(instance.raise_builtin_error(
            "ImportError",
            "exec_module：模块对象没有命名空间字典",
        ));
    };
    let Some(name) = instance
        .dict_get(namespace, "__name__")
        .and_then(|object| instance.text_of(object))
        .map(|text| text.to_owned())
    else {
        return Err(instance.raise_builtin_error(
            "ImportError",
            "exec_module：模块没有 __name__",
        ));
    };
    if std::env::var_os("PYAWA_IMPORT_DEBUG").is_some() {
        eprintln!("[loader_exec] name={name}");
    }
    if !pyawa_core::executor::import::exec_module_into_namespace(instance, &name, namespace)? {
        return Err(instance.raise_builtin_error(
            "ImportError",
            &format!("exec_module：找不到模块 {name} 的源码"),
        ));
    }
    Ok(instance.retain(instance.singletons().none()))
}

/// finder 的 `find_spec`：**只定位** ✓（`IM-31` 的 finder 半 ✓ —— 第 216／217 轮证明：把"装"放进来
/// 会让嵌套导入**重入**导入机制 ✗），命中就给 spec ✓，否则 `None` ✓。
fn finder_find_spec(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    let none = instance.retain(instance.singletons().none());
    let Some(name) = args.first().and_then(|object| instance.text_of(*object)).map(|t| t.to_owned())
    else {
        return Ok(none);
    };
    // **`path` 实参（父包的 `__path__`）**（round 102 重新接线）：Python importlib 对**子模块**会把
    // 父包的 `__path__` 交进来 ✓ —— 有它就在里面找 ✓；没有就回退 `sys.path` 的顶层定位 ✓。
    //
    // round 99 曾因语料 `test.typinganndata.partialexecution` 出新差异而撤回 ✗；round 100 定位到
    // 那是**模块 `__package__` 口径错**（包给了父包名 ✗）造成的 —— 口径已修（`import.rs`）⇒
    // 本能力重新接线 ✓（并由 conformance 全量对拍复核 ✓）。
    let search_paths: Option<Vec<String>> = args
        .get(1)
        .copied()
        .and_then(|path| instance.list_items(path))
        .map(|items| {
            items
                .iter()
                .filter_map(|entry| instance.text_of(*entry).map(|text| text.to_owned()))
                .collect()
        });
    let located = match &search_paths {
        Some(paths) if !paths.is_empty() => {
            pyawa_core::executor::import::locate_in_paths(instance, &name, paths)
        }
        _ => {
            if pyawa_core::executor::import::can_locate_through_bridge(instance, &name) {
                Some((false, String::new()))
            } else {
                None
            }
        }
    };
    let Some((is_package, package_directory)) = located else {
        return Ok(none);
    };
    let Some(spec) = module_like(instance, "spec") else {
        return Ok(none);
    };
    set_field(instance, spec, "name", instance.new_str(&name));
    set_field(instance, spec, "origin", instance.new_str(&name));
    set_field(instance, spec, "has_location", instance.retain(instance.singletons().boolean(false)));
    // **Python 层 `importlib._bootstrap` 要的 spec 形状** ✓（task-11）：`_init_module_attrs`
    // **无条件读** `spec.submodule_search_locations`（`Lib/importlib/_bootstrap.py:750`／`786`）
    // 与 `spec.parent`（`:776`）⇒ 缺一个就是 `AttributeError: 'module' object has no attribute …`
    // ✗ ⇒ 经 `importlib.import_module` 的**任何**导入都崩 ✗（纯 `import` 语句走核心 Rust 路径、
    // 不读这个 spec ⇒ 先前没露 ✓，但 `sysconfig`／`test.support` 走 Python 层 importlib ✓）。
    // 本桥**只定位顶层文件模块**（不是包）⇒ `submodule_search_locations` 如实给 `None`；
    // 顶层名字没有点分 ⇒ `parent` 是空串。`_uninitialized_submodules` 是
    // `_find_and_load_unlocked` 给**父包**做的循环导入簿记（`:_bootstrap.py:1340`）——顶层用不到，
    // 但补空表更稳 ✓（`_load_unlocked` 会往 spec 上写 `_initializing`，属性可写 ✓）。
    let locations = if is_package {
        let entry = instance.new_str(&package_directory);
        instance.new_list(vec![entry])
    } else {
        instance.retain(instance.singletons().none())
    };
    set_field(instance, spec, "submodule_search_locations", locations);
    set_field(instance, spec, "parent", instance.new_str(""));
    set_field(instance, spec, "_uninitialized_submodules", instance.new_list(Vec::new()));
    if let Some(loader) = module_like(instance, "loader") {
        set_field(instance, loader, "create_module", native_fn(instance, "create_module", loader_create));
        set_field(instance, loader, "exec_module", native_fn(instance, "exec_module", loader_exec));
        set_field(instance, spec, "loader", loader);
    }
    Ok(spec)
}

/// 把 finder 挂进 `sys.meta_path` ✓ —— **必须在 `sys` 模块建好之后**调用 ✓（第 230 轮实测的挂载点 ✓）。
pub fn install_meta_path(instance: &pyawa_core::Instance) {
    let Some(modules) = instance.modules() else { return };
    let Some(sys_object) = instance.dict_get(modules, "sys") else { return };
    let Some(namespace) = pyawa_core::mounted_instance_dict(instance, sys_object) else { return };
    let Some(finder) = module_like(instance, "finder") else { return };
    set_field(instance, finder, "find_spec", native_fn(instance, "find_spec", finder_find_spec));
    let meta_path = instance.new_list(vec![finder]);
    instance.dict_set(namespace, "meta_path", meta_path);
}

pub fn set_module_search_path(instance: &pyawa_core::Instance, directories: &[String]) {
    let Some(modules) = instance.modules() else {
        return;
    };
    let Some(sys_object) = instance.dict_get(modules, "sys") else {
        return;
    };
    let Some(namespace) = pyawa_core::mounted_instance_dict(instance, sys_object) else {
        return;
    };
    sys_module::set_path(instance, namespace, directories);
}

/// **宿主路径 ⇒ `sys.path` 里的 guest 名**（`PLAN §12.20` W5）。
///
/// `sys.path` 放的是 **guest 名**（VM 的 `resolve_path` 按 guest 空间解释它，再由 fs provider
/// 映射回宿主；见 `pyawa-runtime` 的 `fs_windows` 模块文档）。Linux 上宿主绝对路径本来就以 `/`
/// 开头 ⇒ **逐字节不变**；Windows 上宿主路径形如 `D:\a\b`（不是 guest 绝对名）⇒ 先转成
/// `/D:/a/b`（`D:\` ⇒ `/D:/`），否则 import 会拿它当相对名、从 cwd 拼出**不存在**的路径。
///
/// 相对路径按**宿主 cwd** 绝对化后再转（安装发生在脚本执行前，guest cwd 初值就取自宿主 cwd，
/// 两者同源）；宿主 cwd 取不到 ⇒ 原样转（如实：尽力而为，不伪造）。
#[cfg(not(windows))]
pub fn guest_path_for_sys_path(host: &std::path::Path) -> String {
    host.to_string_lossy().into_owned()
}

/// Windows 版：见上一条（`D:\a\b` ⇒ `/D:/a/b`）。
#[cfg(windows)]
pub fn guest_path_for_sys_path(host: &std::path::Path) -> String {
    // 相对路径先按宿主 cwd 绝对化：`foo` ⇒ `C:\cwd\foo` ⇒ `/C:/cwd/foo`。
    let absolute;
    let host = if host.is_absolute() {
        host
    } else {
        match std::env::current_dir() {
            Ok(cwd) => {
                absolute = cwd.join(host);
                &absolute
            }
            Err(_) => host,
        }
    };
    // guest 空间统一 `/`（`fs_windows` 对 `\` 也等价归一；这里先转好，`sys.path` 里是规范形）。
    let unified = host.to_string_lossy().replace('\\', "/");
    if unified.starts_with('/') {
        // 已是 guest 形态（含根相对 `\foo` ⇒ `/foo`）：原样。
        unified
    } else {
        // `D:/a/b` ⇒ `/D:/a/b`；空串 ⇒ `/`（guest 根）。
        format!("/{unified}")
    }
}

/// **组合根装配**（`CM-14`）：把**内建名字空间**与 `sys`（含 `stdout`／`stderr`）装进实例 ✓。
///
/// `print` 的目的地就是这里的那个 `sys.stdout` 对象 ✓ —— `CM-26` 的链路
/// `print ⇒ sys.stdout ⇒ _io ⇒ fs` ✓。**调用方是组合根**（CLI／语料 harness ✓）；
/// 本函数只做装配，不碰平台 ✓（`CX-4`）。
pub fn install(instance: &pyawa_core::Instance, program: &str, arguments: &[String]) {
    let builtins = builtins_module::build(instance);
    // **原生函数的来源模块**（task-6／缺口2）：`import builtins` 里的函数参照报 `builtins`
    // （`len.__module__ == "builtins"`）⇒ 在**装模块的集中路径**统一登记 ✓。
    instance.register_namespace_native_modules(builtins, "builtins");
    let sys = sys_module::build(instance);
    instance.register_namespace_native_modules(sys, "sys");
    let stdout = instance
        .dict_get(sys, "stdout")
        .expect("`sys.stdout` 由 `sys_module::build` 装好");
    let handle = instance.new_int(_io_module::STDOUT_HANDLE as i64);
    instance.dict_set(builtins, "__stdout__", stdout);
    instance.dict_set(builtins, "__stdout_handle__", handle);
    instance.set_builtins(Some(builtins));
    // `sys.path`：`site.py`（`IM-24`）还没接 ⇒ 组合根先把**脚本所在目录**放进去 ✓
    // （与参照实现的 `sys.path[0]` 同义 ✓；没有目录（如占位名）就留空表 ✓）。
    // **W5**：每一格都经 [`guest_path_for_sys_path`] 转成 guest 名（Linux 上不变；Windows 上
    // `D:\…` ⇒ `/D:/…`）—— `sys.path` 里必须是 guest 名，import 的 fs 解析才找得到。
    let mut path_entries: Vec<String> = Vec::new();
    if let Some(directory) = std::path::Path::new(program).parent() {
        if !directory.as_os_str().is_empty() {
            path_entries.push(guest_path_for_sys_path(directory));
        }
    }
    // **`PYTHONPATH`**（`P3-33`）：参照的 `sys.path` 次序是 `[脚本所在目录, PYTHONPATH 各项, Lib]`
    // ——这里插在**脚本目录之后、`Lib/` 之前** ✓。用 `std::env::split_paths` 按平台分隔符拆 ✓；
    // **整体空串 ⇒ 不加项** ✓；**空组件** ⇒ 参照取 **cwd 的绝对路径** ✓（实测：`PYTHONPATH=:x`
    // ⇒ `sys.path[1]` 是 cwd）。`std::env` 不违反 `CX-4`（`posix_module` 有先例 ✓）。
    // **W5**：三个来源（脚本目录／`PYTHONPATH` 每项（含空组件取 cwd 那条）／`Lib/`）全部经
    // [`guest_path_for_sys_path`] 转换（Windows 上宿主绝对路径不是 guest 绝对名）。
    if let Ok(pythonpath) = std::env::var("PYTHONPATH") {
        if !pythonpath.is_empty() {
            for component in std::env::split_paths(&pythonpath) {
                if component.as_os_str().is_empty() {
                    if let Ok(cwd) = std::env::current_dir() {
                        path_entries.push(guest_path_for_sys_path(&cwd));
                    }
                } else {
                    path_entries.push(guest_path_for_sys_path(&component));
                }
            }
        }
    }
    // **暂由组合根把 `Lib/` 放进 `sys.path`**（第 138 轮）——按 `IM-24`／`IM-26`（**A2**）这活
    // 最终归 `site.py` ✗，在它落地之前先由组合根代劳 ✓（与 `sys.path[0]` 同一条口径 ✓）。
    // 取可执行文件旁的 `Lib/`（仓库布局：`<root>/Lib` ✓）；不存在就**不放**（如实 ✓）。
    // **向上找**含 `Lib/os.py` 的目录（最多 4 级 ✓）——比硬编码层级稳 ✓；找不到就**不放**（如实 ✓）。
    let mut cursor = Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")));
    let mut lib_directory = None;
    for _ in 0..4 {
        let Some(directory) = cursor else { break };
        let candidate = directory.join("Lib");
        if candidate.join("os.py").is_file() {
            lib_directory = Some(candidate);
            break;
        }
        cursor = directory.parent();
    }
    if let Some(lib_directory) = lib_directory {
        path_entries.push(guest_path_for_sys_path(&lib_directory));
    }
    sys_module::set_path(instance, sys, &path_entries);
    // `sys.argv` 按**真实入口**改写 ✓（`["<程序名>", <参数>…]`）
    sys_module::set_argv(instance, sys, program, arguments);
    // **模块表**（`IM-`：`import` 查的就是它 ✓）——与 `sys.modules` 是**同一份 dict** ✓（一处真相）；
    // `sys` 先放进去（别的模块随各自落地再加 ✓）
    let modules = instance
        .dict_get(sys, "modules")
        .expect("`sys.modules` 由 `sys_module::build` 装好");
    // 模块表里要放**模块对象**（不是名字空间字典 ✗）：属性查找走 `mounted_instance_dict` ✓
    // `module` 在 `TS-41` 的探测表里 ✓，但引导期不一定要用到它（可能没登记）⇒ 缺就建 ✓
    let module_type = instance
        .type_named("module")
        .unwrap_or_else(|| instance.new_attribute_type("module"));
    let sys_object = instance
        .alloc(AttributeObject::new(
            module_type,
            core::cell::RefCell::new(Some(sys)),
        ))
        .into_raw()
        .cast::<pyawa_core::Header>();
    instance.dict_set(modules, "sys", sys_object);
    // **其余 Rust 侧模块**（第 134 轮）：它们都已实现 ✓，只是**没登记** ✗ ⇒ `import itertools`
    // 之类会掉进"按 sys.path 找不到" ✗。这里照 `sys` 那套包成模块对象放进模块表 ✓
    // （`sys.modules` 与模块表是**同一份** dict ✓ —— 一处真相 ✓）。
    // 注意：`errno` 的常量按 `CM-20` 由**宿主注入**（`install_errno` 另接 ✓），这里不碰 ✓。
    // **名字用各模块自己的 `NAME`** ✓（一处真相 ✓）——参照里 `_imp` 是这个名字 ✓
    //（`imp` 在 3.14 **已被移除** ✗，我先前硬编码 `imp` 当场被对拍抓住 ✓）。
    // **`errno`**（第 134 轮）：它的常量按 `CM-20` 由**宿主注入**到实例 ✓ ⇒ 从实例取整表 ✓
    //（`PLAN` §9.4 第 4 条点名它是"不依赖能力域的第一个 stdlib 模块" ✓，也是 M3 档位里的一个 ✓）。
    {
        let constants = instance.platform_constants();
        let namespace = errno_module::build(instance, &constants);
        instance.register_namespace_native_modules(namespace, errno_module::NAME);
        let module = instance
            .alloc(AttributeObject::new(
                module_type,
                core::cell::RefCell::new(Some(namespace)),
            ))
            .into_raw()
            .cast::<pyawa_core::Header>();
        instance.dict_set(modules, errno_module::NAME, module);
let namespace = _sre_module::build(instance);
        instance.register_namespace_native_modules(namespace, _sre_module::NAME);
        let module = instance
            .alloc(AttributeObject::new(
                module_type,
                core::cell::RefCell::new(Some(namespace)),
            ))
            .into_raw()
            .cast::<pyawa_core::Header>();
        instance.dict_set(modules, _sre_module::NAME, module);
    }
    // **`builtins` 模块** ✓（第 195 轮）：参照里它就是**内建命名空间本身** ✓
    //（`import builtins` 之后 `builtins.len is len` ✓）⇒ 这里**不另建 dict** ✓，直接把那份命名空间
    // 登记成一个模块 ✓。为什么单独写 ✓：其余模块用 `build` **新建** dict ✓，它不建 ✓。
    if let Some(namespace) = instance.builtins() {
        let module = instance
            .alloc(AttributeObject::new(
                module_type,
                core::cell::RefCell::new(Some(namespace)),
            ))
            .into_raw()
            .cast::<pyawa_core::Header>();
        instance.dict_set(modules, "builtins", module);
    }
    for (name, build) in module_builders() {
        let name = *name;
        let build = *build;

        let namespace = build(instance);
        // **原生函数的来源模块登记**（task-6／缺口2）——**唯一集中入口**：模块表里的每个模块
        // 建完名字空间后，把其中的 `builtin_function_or_method`（以及类型字典里的原生方法）
        // 按模块名登记进每实例旁表 ⇒ `__module__` 如实报告来源（`_csv.reader ⇒ "_csv"`、
        // `math.sqrt ⇒ "math"`）。未登记（内建命名空间／core 自造）默认仍是 `builtins`。
        instance.register_namespace_native_modules(namespace, name);
        let module = instance
            .alloc(AttributeObject::new(
                module_type,
                core::cell::RefCell::new(Some(namespace)),
            ))
            .into_raw()
            .cast::<pyawa_core::Header>();
        instance.dict_set(modules, name, module);
    }
    instance.set_modules(Some(modules));
    // `pyexpat` 的 `errors`／`model` 两个**模块对象**要挂回 `pyexpat` 命名空间
    //（`xml.parsers.expat` 的重导出用 `sys.modules[...] = model/errors`，必须是模块对象 ✓）。
    pyexpat_module::install_submodules(instance);
    install_meta_path(instance);

}
