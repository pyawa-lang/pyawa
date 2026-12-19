// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`sys.getsizeof(object[, default])`**（P3-38 S3e-3，task-67）：
/// 先走用户类的 `__sizeof__` 协议（参照同一协议）；没有就走**本实现**的真实占用口径
/// （[`Instance::object_sizeof`] —— 对象头＋载荷＋容器指针数组；**不冒充** CPython 的具体数字）。
/// `default` 只在 `__sizeof__` 抛 `TypeError` 时兜底（照参照 ✓）。
pub(crate) fn getsizeof_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    if args.len() > 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("getsizeof() takes at most 2 arguments ({} given)", args.len()),
        ));
    }
    let mut object: Option<NonNull<Header>> = args.first().copied();
    let mut default: Option<NonNull<Header>> = args.get(1).copied();
    for (key, value) in kwargs {
        let Some(name) = instance.text_of(*key) else { continue };
        match name {
            "object" => object = Some(*value),
            "default" => default = Some(*value),
            other => {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("getsizeof() got an unexpected keyword argument '{other}'"),
                ))
            }
        }
    }
    let Some(object) = object else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "getsizeof() missing required argument 'object' (pos 1)",
        ));
    };
    // **`__sizeof__` 协议**：用户类定义了就用它（返回 int）；`TypeError` 且有 default ⇒ default。
    if let Some(method) = instance.type_lookup(instance.type_of(object), "__sizeof__") {
        match pyawa_core::executor::call::call_value(instance, method, &[object], &[]) {
            Ok(result) => {
                if let Some(size) = instance.int_of(result).and_then(|int| int.to_i64()) {
                    instance.release(result);
                    return Ok(instance.new_int(size));
                }
                instance.release(result);
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    "__sizeof__() should return an int",
                ));
            }
            Err(pyawa_core::ExecError::Raised { exception }) => {
                // stdlib `forbid(unsafe_code)` ⇒ 只走安全访问器（`type_of`／`type_name`）✓。
                let exception_name = instance.type_name(instance.type_of(exception.get()));
                if exception_name == "TypeError" {
                    if let Some(default) = default {
                        // **RAII**：还 `Err` 那份（清槽口径同旧 `discard_raised`），再走缺省值。
                        exception.discard();
                        return Ok(instance.retain(default));
                    }
                }
                return Err(pyawa_core::ExecError::Raised { exception });
            }
            Err(error) => return Err(error),
        }
    }
    Ok(instance.new_int(instance.object_sizeof(object) as i64))
}

/// **`sys.exit([code])`** ✓（`P3-32`）：**实现＝抛 `SystemExit`** ✓（参照同义：`sys.exit` 本身
/// 不直接退出进程，`except SystemExit` 必须能接住）——进程级退出码由组合根在**未捕获**时解释
/// （`pyawa_core::executor::ExitDisposition`）。
///
/// 参数校验照参照 3.14.4 **实测**（关键字**先判**）：
/// - 带关键字 ⇒ `sys.exit() takes no keyword arguments`；
/// - 位置实参 ≥2 ⇒ `exit expected at most 1 argument, got N`（N 是实际个数）；
/// - 0 参 ⇒ `SystemExit()`；1 参 ⇒ `SystemExit(该参)`（`int`／`None`／别的都原样交给异常载荷，
///   退出码／`stderr` 文本的解释在组合根那一处，**不在**这里）。
///
/// `CX-22`：载荷布局只有核心能碰 ⇒ 造异常走 `raise_builtin_with_args_public`。
pub(crate) fn exit_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "sys.exit() takes no keyword arguments",
        ));
    }
    if args.len() >= 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("exit expected at most 1 argument, got {}", args.len()),
        ));
    }
    // 实参进异常对象 ⇒ 每项交一份**新引用**（`new_exception_with_args` 接手）。
    let payload: Vec<NonNull<Header>> = args.iter().map(|argument| instance.retain(*argument)).collect();
    Err(pyawa_core::executor::raise_builtin_with_args_public(
        instance, "SystemExit", payload,
    ))
}

/// 建 `sys` 模块的命名空间（**新引用** 的 `dict`）。
/// **编码名**（第 265 轮）：`sys.getfilesystemencoding()`／`sys.getdefaultencoding()` ✓。
///
/// 值取参照实测：两者都是 `utf-8`（本层还没有"按平台查编码"的能力，如实）。
pub(crate) fn encoding_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    Ok(instance.new_str("utf-8"))
}

/// **`sys.getfilesystemencodeerrors()`**（task-61 收尾，P3-38 S3b）：参照实测
/// **`'surrogateescape'`**（不是编码名 ✗）。
///
/// 旧实现把三个名字共用一个原生、想用"绑定 self 的函数名"区分值 ⇒ **模块函数调用时
/// `bound` 为 `None`** ⇒ `getfilesystemencodeerrors()` 一直误报 `'utf-8'` ✗ ⇒ `Lib/os.py` 的
/// `fsdecode` 拿 `'utf-8'` 当错误处理器名 ⇒ `LookupError: unknown error handler name 'utf-8'`
/// （真 bug）。这里拆成独立原生，名称与值都照参照。
pub(crate) fn filesystem_encode_errors_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    Ok(instance.new_str("surrogateescape"))
}

pub fn build(instance: &Instance) -> NonNull<Header> {
    let namespace = instance.new_dict();

    // `argv`：启动参数列表。REPL／嵌入式默认 `[""]`（`-c` 入口由 CLI 改写，§5.2.3）
    let empty = instance.new_str("");
    let argv = instance.new_list(vec![empty]);
    instance.dict_set(namespace, "argv", argv);
    // `path`：由 `site.py` 构建（`IM-24`）——本层只暴露这个列表，不另立路径逻辑
    let path = instance.new_list(Vec::new());
    instance.dict_set(namespace, "path", path);
    // `modules`：import 系统的模块表；import 未接之前只保证这个键存在
    let modules = instance.new_dict();
    instance.dict_set(namespace, "modules", modules);
    // **`path_importer_cache`／`path_hooks`**（P3-38 S3e-2）：`importlib._bootstrap_external`
    // （`invalidate_caches`／`_path_importer_cache`）、`pkgutil.get_importer`、`runpy` 一族都会读写
    // 这两格（先前缺属性 ⇒ `AttributeError: 'module' object has no attribute
    // 'path_importer_cache'`）。**本层诚实面** ✗：Pyawa 的导入在原生侧（不走 Python 查找器），
    // 所以缓存起始为空 `dict`、钩子为空 `list` —— 这正是"一个查找器也没装"的**真实表示** ✓
    // （不伪造 zipimporter／FileFinder；`importlib.invalidate_caches()` 对空缓存是合法 no-op ✓）。
    let path_importer_cache = instance.new_dict();
    instance.dict_set(namespace, "path_importer_cache", path_importer_cache);
    let path_hooks = instance.new_list(Vec::new());
    instance.dict_set(namespace, "path_hooks", path_hooks);
    // **`builtin_module_names`**（第 138 轮）：`Lib/os.py` 靠 `'posix' in sys.builtin_module_names`
    // 选平台分支 ✓ ⇒ 报我们**真正内建**的那些名字 ✓（如实 ✓；CPython 这里是元组 ✓）。
    // **第 280 轮据实修正** ✗：先前写的是 `imp`（3.14 已移除 ✗）且漏了 `_io`／`_warnings`／`_weakref`／
    // `_thread` ✓ —— 而 `_bootstrap._setup` 正是按这张表给模块建 spec 的 ✓ ⇒ 表错一行，import 链就断 ✓。
    // **由模块表派生** ✓（第 403 轮，一处真相 ✓）：先前这张表是手写的 ✗ ⇒ 与 `lib.rs` 的模块表
    // 各自漂移 ✗（新加 `_ast` 时漏同步 ✓ ⇒ 上游按旧表建 spec ⇒ 上限反而 -1 ✗）。
    let builtin_names: Vec<NonNull<Header>> = crate::builtin_module_names()
        .iter()
        .map(|name| instance.new_str(name))
        .collect();
    let builtin_names = instance.new_tuple(builtin_names);
    instance.dict_set(namespace, "builtin_module_names", builtin_names);
    // **`warnoptions`**（第 403 轮）：参照里是"命令行 `-W` 选项"的**列表** ✓（无 `-W` ⇒ 空表 ✓）。
    // 缺它时 `import warnings` 一族在**模块级**就 `AttributeError: module 没有 warnoptions` ✗
    // （实测那一族 **7** 个模块：`warnings`／`codeop`／`sre_compile`／`sre_constants`／`sre_parse`／
    // `_pyrepl.readline`／`nturl2path` ✓）。
    let warnoptions = instance.new_list(Vec::new());
    instance.dict_set(namespace, "warnoptions", warnoptions);
    // **`stdout`／`stderr`**：`_io` 的文本流对象（`CM-26`：`print` 的目的地就是**这两个对象** ✓，
    // 字节经 `_io` 的文本层走 `fs` 域的 `write` ✓；本层不碰平台 ✓ `CX-4`）
    let stdout = crate::_io_module::make_stream(instance, crate::_io_module::STDOUT_HANDLE);
    instance.dict_set(namespace, "stdout", stdout);
    let stderr = crate::_io_module::make_stream(instance, crate::_io_module::STDERR_HANDLE);
    instance.dict_set(namespace, "stderr", stderr);
    // **`sys.stdin`**（round 49）：最小"恒 EOF"文本流（见 `make_stdin_stream` 的如实口径 ✓）。
    let stdin = crate::_io_module::make_stdin_stream(instance);
    instance.dict_set(namespace, "stdin", stdin);
    // **`sys.__stdout__`／`__stderr__`／`__stdin__`**（round 95）：参照里是"**原始**标准流"对象 ✓
    // （本层没有重定向器 ⇒ 与 `stdout`／`stderr`／`stdin` 同一对象 ✓，如实登记偏差 ✓）。
    // 缺它们时 `Lib/shutil.py` 的 `get_terminal_size` 回退路径在**导入期**就读 `sys.__stdout__` ✗
    // ⇒ 官方 `test_shutil` 一上来 `AttributeError: 'module' object has no attribute '__stdout__'` ✗。
    instance.dict_set(namespace, "__stdout__", stdout);
    instance.dict_set(namespace, "__stderr__", stderr);
    instance.dict_set(namespace, "__stdin__", stdin);

    // **`excepthook`／`__excepthook__`** ✓（第 724 轮）：`Lib/threading.py` 的
    // `_make_invoke_excepthook()` 读 `_sys.excepthook` ✓ —— 缺它 `import threading` 走到
    // **71 个名字**处报 `AttributeError: 'module' object has no attribute 'excepthook'` ✗（实测 ✓）。
    // **如实口径** ✗：完整回溯要 `traceback`／`textwrap`，后者被 look-around 正则挡着 ✓
    // ⇒ 这里只打**类型与消息**一行到 `stderr` ✓（不伪造完整回溯 ✗）。
    let excepthook = crate::builtins_module::make_native(
        instance,
        "excepthook",
        excepthook_native as pyawa_core::NativeFn,
    );
    instance.dict_set(namespace, "excepthook", excepthook);
    let excepthook_builtin = crate::builtins_module::make_native(
        instance,
        "__excepthook__",
        excepthook_native as pyawa_core::NativeFn,
    );
    instance.dict_set(namespace, "__excepthook__", excepthook_builtin);
    // **`unraisablehook`／`__unraisablehook__`**（round 183）：`test.support.catch_unraisable_exception`
    // 保存／恢复它（`test_frame` 的 teardown 用例）✓；默认实现先给一行式（完整回溯下一轮）。
    let unraisablehook = crate::builtins_module::make_native(
        instance,
        "unraisablehook",
        unraisablehook_native as pyawa_core::NativeFn,
    );
    instance.dict_set(namespace, "unraisablehook", unraisablehook);
    let unraisablehook_builtin = crate::builtins_module::make_native(
        instance,
        "__unraisablehook__",
        unraisablehook_native as pyawa_core::NativeFn,
    );
    instance.dict_set(namespace, "__unraisablehook__", unraisablehook_builtin);
    // **`exc_info()`／`exception()`**（task-26 真实现）：`Lib/threading.py` 的
    // `_make_invoke_excepthook()` 在**模块级**就取 `sys_exc_info = _sys.exc_info` ✓；
    // `unittest` 的错误恢复靠 `sys.exc_info()` 拿真实异常 ✓（先前是如实桩 ⇒ 官方套件一遇
    // 失败就 `issubclass() arg 1 must be a class` abort ✗）。两者都读 `BC-60` ② 的
    // 实例级异常状态 ✓（`PUSH_EXC_INFO`／`POP_EXCEPT` 维护 ✓，见 `executor/step_exceptions.rs` ✓）。
    let exc_info = crate::builtins_module::make_native(
        instance,
        "exc_info",
        exc_info_native as pyawa_core::NativeFn,
    );
    instance.dict_set(namespace, "exc_info", exc_info);
    // `sys.exception()`（3.11+）：同一个状态的**值**那一项 ✓。
    let exception = crate::builtins_module::make_native(
        instance,
        "exception",
        exception_native as pyawa_core::NativeFn,
    );
    instance.dict_set(namespace, "exception", exception);

    // **`sys.exit([code])`** ✓（`P3-32`）：`Lib/` 里遍地 `sys.exit(...)` ✓ —— 实现＝抛 `SystemExit`
    //（参照同义 ✓）；进程级退出码由组合根在**未捕获**时解释 ✓（`ExitDisposition` 一处真相 ✓）。
    let exit = make_native(instance, "exit", exit_native);
    instance.dict_set(namespace, "exit", exit);
    // **`sys.gettrace()`／`settrace()`／`getprofile()`／`setprofile()`** ✓（round 49）：
    // `Lib/doctest.py:1551` 的 `save_trace = sys.gettrace()` ⇒ 缺它时**所有 doctest 文件**一进门就
    // `AttributeError` 中止 ✗（`test_extcall`／`test_genexps`／`test_unpack_ex`／`test_pep646_syntax`
    // 的**唯一**错误就是它 ✓）。本层**没有**调试通道 ⇒ 取值恒 `None`、设值**接受并忽略** ✓
    //（如实口径：真跟踪钩子未接线，行为面等于"没有 trace 函数" ✓）。
    let gettrace = make_native(instance, "gettrace", trace_get_none_native);
    instance.dict_set(namespace, "gettrace", gettrace);
    let settrace = make_native(instance, "settrace", trace_set_native);
    instance.dict_set(namespace, "settrace", settrace);
    let getprofile = make_native(instance, "getprofile", profile_get_none_native);
    instance.dict_set(namespace, "getprofile", getprofile);
    let setprofile = make_native(instance, "setprofile", profile_set_native);
    instance.dict_set(namespace, "setprofile", setprofile);
    // **`sys.displayhook`／`sys.__displayhook__`** ✓（round 49）：`Lib/doctest.py:1563` 保存并换成
    // `sys.__displayhook__` ⇒ 缺一即中止 ✗（4 个 doctest 文件的第二道门 ✓）。最小口径：
    // 值不是 `None` ⇒ 把 `repr(值)` 写进 `sys.stdout` 并置 `builtins._`；`None` ⇒ 不打印 ✓。
    let displayhook = make_native(instance, "displayhook", displayhook_native);
    instance.dict_set(namespace, "displayhook", displayhook);
    let builtin_displayhook = make_native(instance, "__displayhook__", displayhook_native);
    instance.dict_set(namespace, "__displayhook__", builtin_displayhook);
    // **`sys.getsizeof`**（P3-38 S3e-3，task-67）：`test_marshal` 等导入期/用例会读它 ✓。
    let getsizeof = make_native(instance, "getsizeof", getsizeof_native);
    instance.dict_set(namespace, "getsizeof", getsizeof);
    // **`sys.thread_info`**（P3-38 S3e-3，task-67，最小诚实面）：本 VM **没有线程实现**
    // （单线程解释器；`threading` 只是纯 Python 最小面）⇒ 如实给 `name="none"`、
    // `lock=None`、`version=None`（参照在有 pthread 的构建里给 `pthread`／`semaphore`／`NPTL…`；
    // 这是**平台/实现差异**，不冒充）。官方 `test_threadsignals` 读 `.name`／`.lock`／`.version`
    // 做能力判断（不是 pthread ⇒ 相关用例跳过 ✓）。
    let thread_info_type = instance.new_attribute_type("thread_info");
    let thread_info_attributes = instance.new_dict();
    let thread_info_name = instance.new_str("none");
    instance.dict_set(thread_info_attributes, "name", thread_info_name);
    let none = instance.singletons().none();
    instance.dict_set(thread_info_attributes, "lock", none);
    instance.dict_set(thread_info_attributes, "version", none);
    let thread_info = instance
        .alloc(AttributeObject::new(
            thread_info_type,
            RefCell::new(Some(thread_info_attributes)),
        ))
        .into_raw()
        .cast::<Header>();
    instance.dict_set(namespace, "thread_info", thread_info);

    // **`_getframe`** ✓（第 230 轮）：`_collections_abc.py:89` 的 `sys._getframe().f_locals` 要它 ✓。
    let getframe = crate::builtins_module::make_native(
        instance,
        "_getframe",
        pyawa_core::getframe_native as pyawa_core::NativeFn,
    );
    instance.dict_set(namespace, "_getframe", getframe);
    // **`_getframemodulename([depth])`** ✓（第 617 轮）：`collections.namedtuple` 先试它 ✓
    //（`Lib/collections/__init__.py:519-527` ✓）—— 免得走我们没接的 `f_globals` ✗。
    let getframemodulename = make_native(
        instance,
        "_getframemodulename",
        pyawa_core::getframemodulename_native,
    );
    instance.dict_set(namespace, "_getframemodulename", getframemodulename);
    // **`sys.getfilesystemencoding()`／`getdefaultencoding()`** ✓（第 265 轮）：`Lib/os.py` 的
    // `_create_environ_mapping()` 调前者 ✓ ⇒ 缺了它 `import os` 就停在那儿 ✗（实测 ✓）。
    // 值取**参照在本机的实测值** ✓（`utf-8` ✓）——**如实记** ✗：本层还没有"按平台查编码"的能力 ✓。
    for name in ["getfilesystemencoding", "getdefaultencoding"] {
        let native =
            crate::builtins_module::make_native(instance, name, encoding_native as pyawa_core::NativeFn);
        instance.dict_set(namespace, name, native);
    }
    // **`getfilesystemencodeerrors()`** 是**错误处理器名**（`'surrogateescape'`），不是编码名 ✗
    // —— 旧实现三个名字共用一个原生 ⇒ 模块函数调用时 `bound == None` ⇒ 一直误报 `'utf-8'`
    // ⇒ `os.fsdecode` 报 `LookupError: unknown error handler name 'utf-8'`（task-61 收尾真 bug）。
    let encode_errors = crate::builtins_module::make_native(
        instance,
        "getfilesystemencodeerrors",
        filesystem_encode_errors_native as pyawa_core::NativeFn,
    );
    instance.dict_set(namespace, "getfilesystemencodeerrors", encode_errors);

    // 语言版本（供特性检测）
    let (major, minor, micro, release_level, serial) = LANGUAGE_VERSION;
    let version_info = instance.new_tuple(vec![
        instance.new_int(i64::from(major)),
        instance.new_int(i64::from(minor)),
        instance.new_int(i64::from(micro)),
        instance.new_str(release_level),
        instance.new_int(i64::from(serial)),
    ]);
    instance.dict_set(namespace, "version_info", version_info);
    if let Some(hexversion) = hexversion(LANGUAGE_VERSION) {
        let encoded = instance.new_int(hexversion);
        instance.dict_set(namespace, "hexversion", encoded);
    }

    // 构建串：必须含 `pyawa`
    let version = instance.new_str(&version_string());
    instance.dict_set(namespace, "version", version);
    // **`float_repr_style`**（round 74）：本层 `repr(float)` 是"最短往返"（Rust 的 `{:?}`）
    // ⇒ 与参照 3.14 一样报 `'short'` ✓ —— `test_statistics` 在**导入期**读它 ✗（先前缺 ⇒
    // `AttributeError: 'module' object has no attribute 'float_repr_style'` ✗）。
    let float_repr_style = instance.new_str("short");
    instance.dict_set(namespace, "float_repr_style", float_repr_style);
    // **`copyright`**（M5 体量实测的窄修 ✓）：`Lib/site.py:467-469` 的 `setcopyright()` 直接取
    // `sys.copyright` ⇒ 缺这个属性时 `import site` 在**模块级**就
    // `AttributeError: 'module' object has no attribute 'copyright'` ✗（实测 ✓，P3-28 ② 的前置）。
    // 值＝**参照 3.14.4 的原文** ✓（`Lib/` 逐字同步自 CPython ⇒ 该声明随库走；`sys.copyright` 属
    // `DESIGN.md` §9 的"实现观测面"，这里只保证**存在且为 str**，不声称 Pyawa 自身的版权归属）。
    let copyright = instance.new_str(
        "Copyright (c) 2001 Python Software Foundation.\nAll Rights Reserved.\n\n\
         Copyright (c) 2000 BeOpen.com.\nAll Rights Reserved.\n\n\
         Copyright (c) 1995-2001 Corporation for National Research Initiatives.\nAll Rights Reserved.\n\n\
         Copyright (c) 1991-1995 Stichting Mathematisch Centrum, Amsterdam.\nAll Rights Reserved.",
    );
    instance.dict_set(namespace, "copyright", copyright);
    // **前缀一族** ✓（第 196 轮）：`Lib/site.py` 一导入就用 `sys.prefix` ✓。
    // **真值来源** ✓：与参照**同一路数** —— 由**可执行文件的位置**推 ✓（`current_exe` 的父目录 ✓）；
    // 推不出来就退到 `"."` ✓（**如实**：本层还没有"安装前缀"这个概念 ✓）。
    let prefix_text = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|parent| parent.to_string_lossy().into_owned()))
        .unwrap_or_else(|| ".".to_owned());
    for name in ["prefix", "exec_prefix", "base_prefix", "base_exec_prefix"] {
        let value = instance.new_str(&prefix_text);
        instance.dict_set(namespace, name, value);
    }
    // **`platlibdir`** ✓（参照 linux 给 `lib`、Windows 给 `DLLs` —— W5 见 [`PLATLIBDIR`]）、
    // **`platform`** ✓（**一处真相**：`crate::PLATFORM` ⇒ linux／`win32`；W5）、
    // **`executable`** ✓（就是本进程的可执行文件 ✓ —— 与 `prefix` **同一处真相** ✓）。
    for (name, value) in [
        ("platlibdir", PLATLIBDIR),
        ("platform", crate::PLATFORM),
        ("executable", &prefix_text),
    ] {
        let text = instance.new_str(value);
        instance.dict_set(namespace, name, text);
    }

    // **`sys.flags`** ✓（第 196 轮）：`Lib/site.py` 读 `verbose`／`no_user_site`／`ignore_environment` ✓。
    // **如实自报** ✓：本层**没有**命令行开关解析（CLI 只收脚本路径 ✓）⇒ 这些位**一律 0** ✓ ——
    // 这与参照"不带任何开关"时的取值**完全一致** ✓。
    let flags_type = instance.new_attribute_type("sys.flags");
    // **全集** ✓（第 196 轮）：参照的 `sys.flags` 字段名逐个照抄 ✓ —— 值与"不带开关"一致 ✓；
    // **两处例外**是**诚实的真值** ✓：`hash_randomization`（3.4 起默认开 ✓）与 `int_max_str_digits`（默认 4300 ✓）。
    let flag_fields: [(&str, i64); 21] = [
        ("debug", 0),
        ("inspect", 0),
        ("interactive", 0),
        ("optimize", 0),
        ("dont_write_bytecode", 0),
        ("no_user_site", 0),
        ("no_site", 0),
        ("ignore_environment", 0),
        ("verbose", 0),
        ("bytes_warning", 0),
        ("quiet", 0),
        ("hash_randomization", 1),
        ("isolated", 0),
        ("dev_mode", 0),
        ("utf8_mode", 0),
        ("warn_default_encoding", 0),
        ("int_max_str_digits", 4300),
        ("safe_path", 0),
        ("is_venv", 0),
        ("thread_inherit_context", 0),
        ("context_aware_warnings", 0),
    ];
    for (field, value) in flag_fields {
        let number = instance.new_int(value);
        instance.set_type_attribute(flags_type, field, number);
    }
    let flags = instance.alloc(AttributeObject::new(flags_type, core::cell::RefCell::new(None)));
    instance.dict_set(namespace, "flags", flags.into_raw().cast::<Header>());

    // 与实现无关的常量
    let maxunicode = instance.new_int(0x10FFFF);
    instance.dict_set(namespace, "maxunicode", maxunicode);
    let maxsize = instance.new_int(isize::MAX as i64);
    instance.dict_set(namespace, "maxsize", maxsize);
    // **`sys.platform`** ✓（第 194 轮：`Lib/importlib/_bootstrap_external.py` 要它 ✓）。
    // **分层说明** ✓：本 crate 不碰平台（`CX-4` ✓）⇒ 这里是**常量** ✓；真值应由**平台集中点**
    // （`pyawa-runtime` ✓ 见 `DESIGN.md` §7）注入 ✓ —— 已登记 ✓。
    let platform = instance.new_str(crate::PLATFORM);
    instance.dict_set(namespace, "platform", platform);
    let byteorder = instance.new_str(byteorder());
    instance.dict_set(namespace, "byteorder", byteorder);

    // `implementation`：点号可访问的命名空间（`CX-13` 的载体）。
    // **是真 `types.SimpleNamespace` 的实例**（round 113）：`Lib/types.py:20` 的
    // `SimpleNamespace = type(sys.implementation)` 要它 ✓ —— 先前造成一个**类型对象** ✗ ⇒
    // `types.SimpleNamespace(a=1)` 报 `sys.implementation() takes no arguments` ✗。
    let name = instance.new_str(IMPLEMENTATION_NAME);
    let tag = instance.new_str(&cache_tag());
    let (impl_major, impl_minor, impl_micro, impl_level, impl_serial) = IMPLEMENTATION_VERSION;
    let impl_version = instance.new_tuple(vec![
        instance.new_int(i64::from(impl_major)),
        instance.new_int(i64::from(impl_minor)),
        instance.new_int(i64::from(impl_micro)),
        instance.new_str(impl_level),
        instance.new_int(i64::from(impl_serial)),
    ]);
    // **`_multiarch`** ✓（task-9）：`sysconfig._get_sysconfigdata_name()` 拼 sysconfigdata 名字要用它
    //（`Lib/sysconfig/__init__.py:394-399`）；值是**构建目标事实**，见 [`multiarch`]。
    let multiarch = instance.new_str(multiarch());
    let isolated = instance.new_bool(true);
    let implementation = pyawa_core::make_simple_namespace(
        instance,
        &[
            ("name", name),
            ("cache_tag", tag),
            ("version", impl_version),
            ("_multiarch", multiarch),
            ("supports_isolated_interpreters", isolated),
        ],
    )
    .expect("SimpleNamespace 类型可建");
    instance.release(name);
    instance.release(tag);
    instance.release(impl_version);
    instance.release(multiarch);
    instance.release(isolated);
    instance.dict_set(
        namespace,
        "implementation",
        implementation,
    );
    instance.release(implementation);

    // **`sys._jit`**（round 16）：模块对象式的三个查询口（见 `jit_query` 的如实说明）。
    // 建法与 `install` 里那些 Rust 侧模块同一手法：`module` 类型 ＋ 挂一个命名空间 dict。
    let jit_namespace = instance.new_dict();
    for (name, handler) in [
        ("is_available", jit_is_available_native as pyawa_core::NativeFn),
        ("is_enabled", jit_is_enabled_native as pyawa_core::NativeFn),
        ("is_active", jit_is_active_native as pyawa_core::NativeFn),
    ] {
        let function = make_native(instance, name, handler);
        instance.dict_set(jit_namespace, name, function);
    }
    let jit_name = instance.new_str("sys._jit");
    instance.dict_set(jit_namespace, "__name__", jit_name);
    // `module` 在引导期不保证登记（与 `lib.rs::install` 的兜底同口径），缺就现建一个。
    let module_type = instance
        .type_named("module")
        .unwrap_or_else(|| instance.new_attribute_type("module"));
    let jit_module = instance
        .alloc(AttributeObject::new(
            module_type,
            core::cell::RefCell::new(Some(jit_namespace)),
        ))
        .into_raw()
        .cast::<Header>();
    instance.dict_set(namespace, "_jit", jit_module);

    // **`sys.monitoring`**（round 19）：最小的 **import 期常量** 面（见 `monitoring_sentinel` 上方
    // 的如实说明）。数值全部照本机 `python3` 3.14.4 逐条实测。
    let monitoring_namespace = instance.new_dict();
    // 工具 id 常量（`bdb.MonitoringBackend.__init__` 用 DEBUGGER_ID）。
    let monitoring_ids: [(&str, i64); 4] = [
        ("DEBUGGER_ID", 0),
        ("COVERAGE_ID", 1),
        ("PROFILER_ID", 2),
        ("OPTIMIZER_ID", 5),
    ];
    for (name, value) in monitoring_ids {
        let number = instance.new_int(value);
        instance.dict_set(monitoring_namespace, name, number);
    }
    // 两个**互不相同**的 `object()` 哨兵（参照 `MISSING`／`DISABLE` 各是独立实例）。
    for name in ["MISSING", "DISABLE"] {
        let sentinel = monitoring_sentinel(instance);
        instance.dict_set(monitoring_namespace, name, sentinel);
    }
    // `sys.monitoring.events`：20 个**整数位**（参照 `types.SimpleNamespace`；见文件头如实偏差）。
    let events_type = instance.new_attribute_type("sys.monitoring.events");
    let monitoring_events: [(&str, i64); 20] = [
        ("NO_EVENTS", 0),
        ("PY_START", 1),
        ("PY_RESUME", 2),
        ("PY_RETURN", 4),
        ("PY_YIELD", 8),
        ("CALL", 16),
        ("LINE", 32),
        ("INSTRUCTION", 64),
        ("JUMP", 128),
        ("BRANCH_LEFT", 256),
        ("BRANCH_RIGHT", 512),
        ("STOP_ITERATION", 1024),
        ("RAISE", 2048),
        ("EXCEPTION_HANDLED", 4096),
        ("PY_UNWIND", 8192),
        ("PY_THROW", 16384),
        ("RERAISE", 32768),
        ("C_RETURN", 65536),
        ("C_RAISE", 131072),
        ("BRANCH", 262144),
    ];
    for (field, value) in monitoring_events {
        let number = instance.new_int(value);
        instance.set_type_attribute(events_type, field, number);
    }
    let events = instance
        .alloc(AttributeObject::new(
            events_type,
            core::cell::RefCell::new(None),
        ))
        .into_raw()
        .cast::<Header>();
    instance.dict_set(monitoring_namespace, "events", events);
    // 工具 API 的名字要在（运行期真调用 ⇒ 如实 NotImplementedError）。
    for (name, handler) in [
        (
            "use_tool_id",
            monitoring_use_tool_id_native as pyawa_core::NativeFn,
        ),
        (
            "free_tool_id",
            monitoring_free_tool_id_native as pyawa_core::NativeFn,
        ),
        ("get_tool", monitoring_get_tool_native as pyawa_core::NativeFn),
        (
            "set_events",
            monitoring_set_events_native as pyawa_core::NativeFn,
        ),
        (
            "get_events",
            monitoring_get_events_native as pyawa_core::NativeFn,
        ),
        (
            "set_local_events",
            monitoring_set_local_events_native as pyawa_core::NativeFn,
        ),
        (
            "get_local_events",
            monitoring_get_local_events_native as pyawa_core::NativeFn,
        ),
        (
            "register_callback",
            monitoring_register_callback_native as pyawa_core::NativeFn,
        ),
        (
            "restart_events",
            monitoring_restart_events_native as pyawa_core::NativeFn,
        ),
        (
            "clear_tool_id",
            monitoring_clear_tool_id_native as pyawa_core::NativeFn,
        ),
    ] {
        let function = make_native(instance, name, handler);
        instance.dict_set(monitoring_namespace, name, function);
    }
    let monitoring_name = instance.new_str("sys.monitoring");
    instance.dict_set(monitoring_namespace, "__name__", monitoring_name);
    let monitoring_module_type = instance
        .type_named("module")
        .unwrap_or_else(|| instance.new_attribute_type("module"));
    let monitoring_module = instance
        .alloc(AttributeObject::new(
            monitoring_module_type,
            core::cell::RefCell::new(Some(monitoring_namespace)),
        ))
        .into_raw()
        .cast::<Header>();
    instance.dict_set(namespace, "monitoring", monitoring_module);

    // `float_info`／`int_info`（§5.2.3 的第 216 轮口径；载体与 `implementation` 同一种：
    // **属性命名空间**——点号可访问，structseq 的元组行为（下标／len／迭代／repr）未接线）。
    //
    // `float_info`：我们与参照**同一个物**（IEEE-754 `f64`）⇒ 逐字段值必须相同（用 std 常量）。
    let float_info_type = instance.new_attribute_type("sys.float_info");
    let float_fields: [(&str, f64); 3] = [
        ("epsilon", f64::EPSILON),
        ("max", f64::MAX),
        ("min", f64::MIN_POSITIVE),
    ];
    for (field, value) in float_fields {
        let number = instance.new_float(value);
        instance.set_type_attribute(float_info_type, field, number);
    }
    // 其余 11 个字段是**整数**（`radix`／`rounds` 与 structseq 的元数据）
    let float_int_fields: [(&str, i64); 11] = [
        ("dig", f64::DIGITS as i64),
        ("mant_dig", f64::MANTISSA_DIGITS as i64),
        ("max_10_exp", f64::MAX_10_EXP as i64),
        ("max_exp", f64::MAX_EXP as i64),
        ("min_10_exp", f64::MIN_10_EXP as i64),
        ("min_exp", f64::MIN_EXP as i64),
        ("radix", f64::RADIX as i64),
        // 参照实测：`rounds == 1`（就近偶数舍入；Rust 侧没有对应的 std 常量）
        ("rounds", 1),
        ("n_fields", 11),
        ("n_sequence_fields", 11),
        ("n_unnamed_fields", 0),
    ];
    for (field, value) in float_int_fields {
        let number = instance.new_int(value);
        instance.set_type_attribute(float_info_type, field, number);
    }
    let float_info =
        instance.alloc(AttributeObject::new(float_info_type, core::cell::RefCell::new(None)));
    instance.dict_set(namespace, "float_info", float_info.into_raw().cast::<Header>());

    // `int_info`：`bits_per_digit`／`sizeof_digit` 是**实现观测面** ⇒ **如实自报**我们的表示
    // （`bigint.rs`：`limbs` 是 **2^32 进制的小端** `Vec<u32>` ⇒ 每"位"32 bit、4 字节），
    // **禁止**照抄参照的 30／4；两个位数上限则**必须**与参照一致（复用核心那两个常量）。
    let int_info_type = instance.new_attribute_type("sys.int_info");
    let int_info_fields: [(&str, i64); 4] = [
        ("bits_per_digit", u32::BITS as i64),
        ("sizeof_digit", core::mem::size_of::<u32>() as i64),
        (
            "default_max_str_digits",
            i64::from(pyawa_core::INT_MAX_STR_DIGITS_DEFAULT),
        ),
        (
            "str_digits_check_threshold",
            i64::from(pyawa_core::INT_MAX_STR_DIGITS_THRESHOLD),
        ),
    ];
    for (field, value) in int_info_fields {
        let number = instance.new_int(value);
        instance.set_type_attribute(int_info_type, field, number);
    }
    let int_info =
        instance.alloc(AttributeObject::new(int_info_type, core::cell::RefCell::new(None)));
    instance.dict_set(namespace, "int_info", int_info.into_raw().cast::<Header>());

    // `hash_info`（第 406 轮 ✓）：`_pydecimal.py:6394` 与 `fractions.py:18` 在**导入期**读
    // `sys.hash_info.modulus`／`.inf`／`.nan` ✓。字段值与参照 3.14.4 **逐字实测**一致
    //（`width=64`、`modulus=2**61-1`、`inf=314159`、`nan=0`、`imag=1000003`、`algorithm='siphash13'`）；
    // 元数据 `n_fields=9`／`n_sequence_fields=9`／`n_unnamed_fields=0` 同参照 ✓。
    // **如实范围** ✗：structseq 的元组行为（下标／`len`／迭代／`repr`）仍未接线（与 `float_info` 同）。
    let hash_info_type = instance.new_attribute_type("sys.hash_info");
    let hash_int_fields: [(&str, i64); 9] = [
        ("width", 64),
        ("modulus", 2_305_843_009_213_693_951),
        ("inf", 314_159),
        ("nan", 0),
        ("imag", 1_000_003),
        ("hash_bits", 64),
        ("seed_bits", 128),
        ("cutoff", 0),
        ("n_fields", 9),
    ];
    for (field, value) in hash_int_fields {
        let number = instance.new_int(value);
        instance.set_type_attribute(hash_info_type, field, number);
    }
    for (field, value) in [
        ("algorithm", "siphash13"),
        ("n_sequence_fields", "9"),
        ("n_unnamed_fields", "0"),
    ] {
        if field == "algorithm" {
            let text = instance.new_str(value);
            instance.set_type_attribute(hash_info_type, field, text);
        } else {
            let number: i64 = value.parse().expect("整数元数据");
            let number = instance.new_int(number);
            instance.set_type_attribute(hash_info_type, field, number);
        }
    }
    let hash_info =
        instance.alloc(AttributeObject::new(hash_info_type, core::cell::RefCell::new(None)));
    instance.dict_set(namespace, "hash_info", hash_info.into_raw().cast::<Header>());

    // `getrefcount`（`OM-22`）
    // **`sys.intern(str)`**（第 335 轮）：上限榜上 `AttributeError: 'module' object has no attribute
    // 'intern'` × 72 个模块就卡这一条 ✓（`Lib/` 里大量 `sys.intern(...)` 用在名字表上 ✓）。
    let intern = make_native(instance, "intern", intern_native);
    instance.dict_set(namespace, "intern", intern);
    // **`sys.abiflags`** ✓（task-23）：Linux 标准构建是**空串** ✓（参照实测 `''` ✓）。
    let abiflags = instance.new_str("");
    instance.dict_set(namespace, "abiflags", abiflags);
    // **`sys._clear_type_descriptors(type, /)`** ✓（task-23）：`Lib/dataclasses.py:1340` 要它 ✓。
    let clear_type_descriptors = make_native(
        instance,
        "_clear_type_descriptors",
        clear_type_descriptors_native,
    );
    instance.dict_set(namespace, "_clear_type_descriptors", clear_type_descriptors);
    // **递归上限两口**：`Lib/dataclasses.py` 一族要 `getrecursionlimit` ✓；`setrecursionlimit`
    // **可升**、夹到 `MAX_SAFE_RECURSION_LIMIT`（`PLAN §12.22` S3）。
    let get_recursionlimit = make_native(instance, "getrecursionlimit", getrecursionlimit_native);
    instance.dict_set(namespace, "getrecursionlimit", get_recursionlimit);
    let set_recursionlimit = make_native(instance, "setrecursionlimit", setrecursionlimit_native);
    instance.dict_set(namespace, "setrecursionlimit", set_recursionlimit);
    let getrefcount = make_native(instance, "getrefcount", getrefcount_native);
    instance.dict_set(namespace, "getrefcount", getrefcount);
    // `sys.is_finalizing()`（C2：`asyncio` 导入期需要）
    let is_finalizing = make_native(instance, "is_finalizing", is_finalizing_native);
    instance.dict_set(namespace, "is_finalizing", is_finalizing);
    // **异步生成器钩子两口**（C2：`asyncio` base_events 的 `_run_forever_setup` 需要）
    let get_hooks = make_native(instance, "get_asyncgen_hooks", get_asyncgen_hooks_native);
    instance.dict_set(namespace, "get_asyncgen_hooks", get_hooks);
    let set_hooks = make_native(instance, "set_asyncgen_hooks", set_asyncgen_hooks_native);
    instance.dict_set(namespace, "set_asyncgen_hooks", set_hooks);

    // **`sys.audit(event, *args)`** ✓（`P3-29` 侦察 B2）：无 hook 注册通道 ⇒ 真语义 no-op（如实：
    // 审计机制未实现，见函数注释）；`http.client` 建连前会调它（`Lib/http/client.py:1031`）。
    let audit = make_native(instance, "audit", audit_native);
    instance.dict_set(namespace, "audit", audit);

    // `int`↔`str` 的位数上限（`TS-45` ①）：读／写各一个入口
    let get_limit = make_native(instance, "get_int_max_str_digits", get_int_max_str_digits_native);
    instance.dict_set(namespace, "get_int_max_str_digits", get_limit);
    let set_limit = make_native(instance, "set_int_max_str_digits", set_int_max_str_digits_native);
    instance.dict_set(namespace, "set_int_max_str_digits", set_limit);

    let module_name = instance.new_str(NAME);
    instance.dict_set(namespace, "__name__", module_name);
    let doc = instance.new_str(DOC);
    instance.dict_set(namespace, "__doc__", doc);
    namespace
}
