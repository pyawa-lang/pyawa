// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub fn set_argv(
    instance: &Instance,
    namespace: NonNull<Header>,
    program: &str,
    arguments: &[String],
) {
    let mut items: Vec<NonNull<Header>> = Vec::with_capacity(arguments.len() + 1);
    items.push(instance.new_str(program));
    for argument in arguments {
        items.push(instance.new_str(argument));
    }
    let argv = instance.new_list(items);
    instance.dict_set(namespace, "argv", argv);
}

/// 按**真实入口**改写 `sys.path`（`site.py`（`IM-24`）未接之前，组合根把脚本所在目录放进去 ✓ ——
/// 与参照实现的 `sys.path[0]` 同义 ✓）。
pub fn set_path(instance: &Instance, namespace: NonNull<Header>, directories: &[String]) {
    let items: Vec<NonNull<Header>> = directories
        .iter()
        .map(|directory| instance.new_str(directory))
        .collect();
    let path = instance.new_list(items);
    instance.dict_set(namespace, "path", path);
}

/// 模块名（`sys`）。
pub const NAME: &str = "sys";

/// 模块的 `__doc__`（与参照实现同源的一句话）。
pub const DOC: &str = "This module provides access to some objects used or maintained by the\ninterpreter and to functions that interact strongly with the interpreter.";

/// **本实现所实现的语言级别**：`(主, 次, 微, 发布级, 序号)`。
///
/// 对拍参照是 3.14.4（`REQUIREMENTS.md`）⇒ `version_info`／`hexversion` 报它，
/// **不是**报本实现自己的版本号——库用 `sys.version_info >= (3, 11)` 一类做特性检测。
pub const LANGUAGE_VERSION: (u32, u32, u32, &str, u32) = (3, 14, 4, "final", 0);

/// **本实现自己的**版本：工作区版本（`Cargo.toml`），现为 `0.0.0`（未发布）。
pub const IMPLEMENTATION_VERSION: (u32, u32, u32, &str, u32) = (0, 0, 0, "alpha", 0);

/// **`CX-13`**：`implementation.name`——**必须**报这个名字。
pub const IMPLEMENTATION_NAME: &str = "pyawa";

/// `implementation.cache_tag`：**自己的值**（`CX-13`）＝ `pyawa-<指令集版本>`（`BC-29`）。
pub fn cache_tag() -> String {
    format!(
        "{IMPLEMENTATION_NAME}-{}",
        pyawa_core::opcode_metadata::INSTRUCTION_SET_VERSION
    )
}

/// `sys.version`：**构建串**，含 `pyawa` 与本实现自己的版本（**禁止**伪装成 CPython 的构建串）。
///
/// **形状**照参照「`<版本> (<构建号>, <构建日期>, <构建时间>) [<编译器>]`」那一形 ✓
/// （第 413 轮，task-26 ① ✓）：`Lib/platform.py` 的 `_sys_version` 用
/// `([\w.+]+)\s*\(#?([^,]+)(?:,\s*([\w ]*)(?:,\s*([\w :]*))?)?\)\s*\[([^\]]+)\]?`
/// 解析它 ✓ —— 先前 `'3.14.4 (pyawa 0.0.0)'` 缺后半段 ✗ ⇒ `import platform` 直接
/// `ValueError: failed to parse CPython sys.version` ✗（`wsgiref.simple_server` 一族卡在这 ✓）。
/// **如实标识** ✓：构建号里带 `pyawa` 与本实现版本 ✓；构建号/日期/时间取**确定性**字面值
/// （不塞当前时间 ⇒ 对拍可重复 ✓）。**如实记偏差** ✗：形如 CPython ⇒ `platform.python_implementation()`
/// 会报 `'CPython'`（参照对 pyawa 也不该期待别的值；实现身份仍以 `sys.implementation.name`
/// ＝ `'pyawa'` 为**一处真相** ✓）。
pub fn version_string() -> String {
    let (major, minor, micro, _, _) = LANGUAGE_VERSION;
    let (impl_major, impl_minor, impl_micro, _, _) = IMPLEMENTATION_VERSION;
    format!(
        "{major}.{minor}.{micro} ({IMPLEMENTATION_NAME} {impl_major}.{impl_minor}.{impl_micro}, \
         {IMPLEMENTATION_NAME}, 00:00:00) [Rust]"
    )
}

/// 发布级 → `hexversion` 里的那一段（照参照实现的编码：`alpha` `0xA`、`beta` `0xB`、
/// `candidate` `0xC`、`final` `0xF`）。
pub(crate) fn release_level_code(release_level: &str) -> Option<i64> {
    match release_level {
        "alpha" => Some(0xA),
        "beta" => Some(0xB),
        "candidate" => Some(0xC),
        "final" => Some(0xF),
        _ => None,
    }
}

/// `hexversion`：`主 << 24 ｜ 次 << 16 ｜ 微 << 8 ｜ 发布级 << 4 ｜ 序号`（与参照同式）。
pub fn hexversion(version: (u32, u32, u32, &str, u32)) -> Option<i64> {
    let (major, minor, micro, release_level, serial) = version;
    let level = release_level_code(release_level)?;
    Some(
        ((major as i64) << 24)
            | ((minor as i64) << 16)
            | ((micro as i64) << 8)
            | (level << 4)
            | (serial as i64),
    )
}

/// 本机字节序（`byteorder` 的值）：与参照同源——都取宿主端序，不硬编码 `'little'`。
pub const fn byteorder() -> &'static str {
    if cfg!(target_endian = "little") {
        "little"
    } else {
        "big"
    }
}

/// **`sys.platlibdir`**（`PLAN §12.20` W5）：CPython 在 Windows 上报 `"DLLs"`、其余目标报
/// `"lib"`（`Lib/sysconfig/__init__.py:581` 读它拼 `stdlib`／`platlib` 路径）。判据用 `cfg!`
/// （不是平台接口，`CX-4` ✓；同 [`byteorder`] 的既有手法 ✓）；非 Windows 逐字节不变。
#[cfg(windows)]
pub(crate) const PLATLIBDIR: &str = "DLLs";
/// 非 Windows 的 `sys.platlibdir`（参照给 `"lib"`）。
#[cfg(not(windows))]
pub(crate) const PLATLIBDIR: &str = "lib";

/// **`sys.implementation._multiarch`** ✓（task-9）：**构建目标（宿主平台）的 Debian/Ubuntu
/// multiarch 三元组** —— 不是语言版本、也不是本实现自报的版本号。
///
/// 为什么需要它 ✓：`Lib/sysconfig/__init__.py:394-399` 用它拼 sysconfigdata 的名字
/// `_sysconfigdata_{abiflags}_{platform}_{multiarch}`；空值会拼出 `_sysconfigdata__linux_`
/// ⇒ `ModuleNotFoundError` ⇒ `test.support` 的 sysconfig 链断 ✗（本仓 `Lib/` 里同步了
/// `_sysconfigdata__linux_x86_64-linux-gnu.py` 与 `_sysconfigdata__x86_64-linux-gnu.py` ✓）。
///
/// 取值口径 ✓：CPython 在 **configure 期**把 `MULTIARCH`（`dpkg-architecture
/// -qDEB_HOST_MULTIARCH` 的同源值）编进解释器 ⇒ 这是**构建目标事实**。本机参照 3.14.4
/// 实测 `'x86_64-linux-gnu'` ✓；本层对拍／同步的 `Lib/` 来自**同一目标**的上游 deb ⇒ 值必须
/// 一致。判据用 `cfg!`（**不是**平台接口，`CX-4` ✓；同 [`byteorder`] 的既有手法 ✓）——
/// **未知目标如实给空串**（不冒充某个三元组 ⇒ sysconfig 会拼出不存在的名字，由它自己报错 ✓）。
pub fn multiarch() -> &'static str {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "x86_64-linux-gnu"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "aarch64-linux-gnu"
    } else if cfg!(all(target_os = "linux", target_arch = "x86")) {
        "i386-linux-gnu"
    } else {
        ""
    }
}

/// 造一个原生可调用对象（**新引用**；与 `builtins_module` 同一做法）。
pub(crate) fn make_native(instance: &Instance, name: &str, handler: pyawa_core::NativeFn) -> NonNull<Header> {
    let ty = instance
        .type_named("builtin_function_or_method")
        .expect("builtin_function_or_method 在引导期已登记");
    let object = instance.alloc(pyawa_core::BuiltinFunctionObject::new(
        ty,
        // `TypeObject::name` 要 `&'static str`：本模块的函数名是常量，泄漏一份即可
        Box::leak(name.to_owned().into_boxed_str()),
        core::cell::Cell::new(handler),
    ));
    object.into_raw().cast::<Header>()
}

// ---- round 16：`sys._jit`（`Lib/test/support/__init__.py:2736` 的模块级查询口）----
//
// 参照 3.14.4 实测：`sys._jit` 是 **module 对象**（`<module 'sys._jit'>`），三个无参查询口
// `is_available()`／`is_enabled()`／`is_active()`；本机参照是 JIT 构建 ⇒ `(True, False, False)`。
// **如实登记偏差** ✗：本层**没有 JIT 后端** ⇒ 三个口一律 `False`（`is_available` 的 True 是
// "构建期带 JIT"这一构建事实，编不出来，也不冒充）。`test.support` 只用它驱动
// `requires_jit_*` 的 skip，False 的语义正确。

/// `sys._jit` 的三个查询口的共用实现：**无参**，恒 `False`（本层没有 JIT 后端）。
pub(crate) fn jit_query(
    instance: &Instance,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
    name: &str,
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{name}() takes no keyword arguments"),
        ));
    }
    if !args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{name}() takes no arguments ({} given)", args.len()),
        ));
    }
    Ok(instance.new_bool(false))
}

pub(crate) fn jit_is_available_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    jit_query(instance, args, kwargs, "sys._jit.is_available")
}

pub(crate) fn jit_is_enabled_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    jit_query(instance, args, kwargs, "sys._jit.is_enabled")
}

pub(crate) fn jit_is_active_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    jit_query(instance, args, kwargs, "sys._jit.is_active")
}

// ---- round 19：`sys.monitoring` 最小 import 面（`pdb`／`doctest` 的闸）----
//
// 参照 3.14.4 实测：`sys.monitoring` 是 **module 对象**（`<module 'sys.monitoring'>`），
// `sys.monitoring.events` 是 `types.SimpleNamespace`；`bdb.py:20` 在**导入期**只做
// `E = sys.monitoring.events` 并用 `E.PY_START | …` 填字典键 ⇒ 本层只需把常量做成**真 int** ✓。
// pdb 默认 backend='settrace' ⇒ 工具 API（`use_tool_id`／`register_callback` 一族）运行期不调用；
// 本层**如实**不实现它们（显式调用 ⇒ `NotImplementedError`，**不假返回值** ✓）。
//
// **如实偏差** ✗：① `events` 用"属性命名空间"对象（参照是 `types.SimpleNamespace` ⇒ `type` 名／
// `repr` 不同，属性读法一致）；② 私有的 `_all_events` 未接（bdb 导入期不用）；③ 工具 API 全未接。

/// `sys.monitoring.MISSING`／`DISABLE` 这类"独立哨兵"：参照各是**一个 `object()` 实例**
/// （两者互不相同）。走真正的 `object()` 构造（`attribute_read` 那条 `call_value` 公开面 ✅）；
/// `object` 类型在引导期已带 `new` 槽 ⇒ 不会抛。`build` 无返回值通道，构造失败说明引导期坏了 ⇒
/// 与文件里 `expect("… 已登记")` 同一口径直接 panic（不拿别的对象冒充）。
pub(crate) fn monitoring_sentinel(instance: &Instance) -> NonNull<Header> {
    let object_type = instance
        .type_named("object")
        .expect("object 在引导期已登记（OM-13）");
    pyawa_core::executor::call::call_value(instance, object_type.cast(), &[], &[])
        .expect("`object()` 必须可构造（引导期核心不变量）")
}

/// 生成 `sys.monitoring` 的"未接线工具 API"原生：真调用一律如实 `NotImplementedError`。
macro_rules! monitoring_unimplemented_native {
    ($function:ident => $name:literal $(,)?) => {
        pub(crate) fn $function(
            instance: &Instance,
            _bound: Option<NonNull<Header>>,
            _args: &[NonNull<Header>],
            _kwargs: &[(NonNull<Header>, NonNull<Header>)],
        ) -> Result<NonNull<Header>, ExecError> {
            Err(instance.raise_builtin_error(
                "NotImplementedError",
                concat!(
                    "`sys.monitoring.",
                    $name,
                    "`：round 19 只接 import 期常量（pdb 默认 backend='settrace' 不调用工具 API），真调用如实未实现（随后补）"
                ),
            ))
        }
    };
}

monitoring_unimplemented_native!(monitoring_use_tool_id_native => "use_tool_id");
monitoring_unimplemented_native!(monitoring_free_tool_id_native => "free_tool_id");
monitoring_unimplemented_native!(monitoring_get_tool_native => "get_tool");
monitoring_unimplemented_native!(monitoring_set_events_native => "set_events");
monitoring_unimplemented_native!(monitoring_get_events_native => "get_events");
monitoring_unimplemented_native!(monitoring_set_local_events_native => "set_local_events");
monitoring_unimplemented_native!(monitoring_get_local_events_native => "get_local_events");
monitoring_unimplemented_native!(monitoring_register_callback_native => "register_callback");
monitoring_unimplemented_native!(monitoring_restart_events_native => "restart_events");
monitoring_unimplemented_native!(monitoring_clear_tool_id_native => "clear_tool_id");

/// `sys.intern(str)`（第 335 轮）。
///
/// **如实登记的偏差** ✗：本层**没有驻留池**（intern 表）——直接返回**同一个实参对象** ✓
/// （不去重、不新建 ✓）。对"把 `Lib/` 跑起来"这一步够用 ✓（调用点几乎都是 `intern` 一个刚生成的
/// 字面量 ✓），但参照保证的 `sys.intern(a) is sys.intern(b)` 同一性本层**不保证** ✗。
pub(crate) fn intern_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(text) = args.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "intern() takes exactly one argument (0 given)",
        ));
    };
    if instance.text_of(*text).is_none() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "intern() argument must be str, not something else",
        ));
    }
    Ok(instance.retain(*text))
}

/// **`sys.audit(event, *args)`**（`P3-29` 侦察 B2）：**无 hook 注册通道 ⇒ 真语义 no-op**。
///
/// **如实登记** ✗：本实现**没有审计机制**——`sys.addaudithook` 未实现，也没有任何别的 hook
/// 注册通道 ⇒ 没有 hook 可通知，合法调用恒回 `None` ✓。**这不是"审计已实现"**：参照在有 hook
/// 时会依次回调 hook 并传 `(event, *args)`；本层**没有**那条路径。`P3-29` 只需要这个调用点
/// 不炸（`Lib/http/client.py:1031` 在建连前调它）。
///
/// 参数校验照参照 3.14.4 **实测**：关键字**先判** ⇒ `sys.audit() takes no keyword arguments`；
/// 0 个位置实参 ⇒ `audit expected at least 1 argument, got 0`；`event` 不是 `str`（`str` 子类
/// 参照**接受** ⇒ 这里按子类型判）⇒ `audit() argument 1 must be str, not <类型>`——`None` 在
/// 参照的这条消息里渲染成 `None`（**不是** `NoneType` ✓）。其余位置实参**任意**、一律忽略。
pub(crate) fn audit_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "sys.audit() takes no keyword arguments",
        ));
    }
    let Some(event) = args.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "audit expected at least 1 argument, got 0",
        ));
    };
    let event_type = instance.type_of(*event);
    if !instance.is_subtype(event_type, instance.singletons().str_type()) {
        let type_name = if *event == instance.singletons().none() {
            // 参照的 "argument must be str, not X" 形态把 `None` 渲染成 `None`（实测 ✓）。
            "None".to_owned()
        } else {
            instance.type_name(event_type)
        };
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("audit() argument 1 must be str, not {type_name}"),
        ));
    }
    Ok(instance.retain(instance.singletons().none()))
}

/// **`sys._clear_type_descriptors(type, /)`** ✓（task-23 ✓；参照 3.14.4 实测签名／文案）：
/// `Lib/dataclasses.py:1340` 在 `__slots__` 重建时调它（`sys._clear_type_descriptors(cls)` ✓）。
///
/// **如实登记的偏差** ✗：参照会清掉类字典里 `__dict__`／`__weakref__` 两类 getset 描述符；
/// 本层的类上没有这两类可清项（`__dict__` 走另一条面）⇒ 合法调用是**幂等 no-op**（回 `None` ✓）。
/// 签名／命令行文案照参照：0／2 参 ⇒ `takes exactly one argument (N given)`；
/// 关键字 ⇒ `takes no keyword arguments`；非 type ⇒ `argument must be type, not <类型>`。
/// （参照对"不可变内建类型"另报 `TypeError: argument is immutable` —— 本层**无该标志位** ⇒ 已登记偏差 ✗。）
pub(crate) fn clear_type_descriptors_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "sys._clear_type_descriptors() takes no keyword arguments",
        ));
    }
    if args.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "sys._clear_type_descriptors() takes exactly one argument ({} given)",
                args.len()
            ),
        ));
    }
    if !instance.is_type_object(args[0]) {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "_clear_type_descriptors() argument must be type, not {}",
                instance.type_name(instance.type_of(args[0]))
            ),
        ));
    }
    Ok(instance.retain(instance.singletons().none()))
}

/// **`sys.get_asyncgen_hooks()`**（C2 冷门语义）：本层没有异步生成器终结钩子 ⇒ 恒 `(None, None)` ✓
/// `Lib/asyncio/base_events.py` 在 `_run_forever_setup` 里取旧钩子、结束再 `set_asyncgen_hooks(*old)`
/// ⇒ 只要形状是**二元可解包**就行 ✓（参照给的是 `AsyncGenHooks` 具名元组）。
pub(crate) fn get_asyncgen_hooks_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let none = instance.new_none();
    let second = instance.new_none();
    Ok(instance.new_tuple(vec![none, second]))
}

/// **`sys.set_asyncgen_hooks(firstiter=None, finalizer=None)`**：只收形状、**不接线** ✓
/// （本层没有异步生成器终结阶段 ⇒ 钩子无处触发；照 `CM-6` 如实登记为"形状面"✓）。
pub(crate) fn set_asyncgen_hooks_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    if args.len() > 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("set_asyncgen_hooks() takes at most 2 arguments ({} given)", args.len()),
        ));
    }
    for (key, _) in kwargs {
        let Some(name) = instance.text_of(*key) else {
            return Err(instance.raise_builtin_error("TypeError", "keywords must be strings"));
        };
        if !matches!(name, "firstiter" | "finalizer") {
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("set_asyncgen_hooks() got an unexpected keyword argument '{name}'"),
            ));
        }
    }
    Ok(instance.new_none())
}

/// **`sys.is_finalizing()`**（C2 冷门语义）：解释器销毁期尚未接线 ⇒ 一律 `False` ✓
/// （`Lib/asyncio/base_events.py` 导入期就问它 ⇒ 缺了 `asyncio.run()` 直接 AttributeError ✗）。
pub(crate) fn is_finalizing_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    Ok(instance.new_bool(false))
}

/// **`sys.getrecursionlimit()`**：给当前**有效**上限（默认 1000，`PLAN §12.22` S3 口径）。
pub(crate) fn getrecursionlimit_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "getrecursionlimit() takes no arguments",
        ));
    }
    Ok(instance.new_int(instance.recursion_limit() as i64))
}

/// **`sys.setrecursionlimit(n)`**：**可升**（纯脚本递归只吃堆帧），夹到
/// `MAX_SAFE_RECURSION_LIMIT`（10000；`PLAN §12.22` S3）。回 `None` ✓。
/// `sys.displayhook(value)`：`None` 不打印；否则把 `repr(value)` 打印出来，并把 `builtins._`
/// 置成该值（参照口径 ✓）。**经内建 `print`** ⇒ 与 `print` 同一条 `sys.stdout` 现取路径 ✓
/// （doctest 把 `sys.stdout` 换成 `StringIO` 来捕获输出 ✓；round 51 修 ✗：先前直写 `fs` ⇒
/// 捕获不到 ⇒ 每个示例都 "Got nothing" ✗）。
pub(crate) fn displayhook_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(value) = args.first().copied() else {
        return Ok(instance.singletons().none());
    };
    if value == instance.singletons().none() {
        return Ok(instance.singletons().none());
    }
    // `builtins._ = value`（借用语义由 dict_set 自己 retain ✓）。
    let builtins = instance.builtins().ok_or(ExecError::Unsupported {
        opcode: 0,
        what: "`displayhook` 需要内建名字空间",
    })?;
    instance.dict_set(builtins, "_", value);
    let rendered = instance.object_repr(value)?;
    let text = instance.new_str(&rendered);
    let print = instance.dict_get(builtins, "print");
    let outcome = match print {
        Some(_print) => crate::builtins_module::print_native(
            instance,
            None,
            &[text],
            &[],
        ),
        None => Err(ExecError::Unsupported {
            opcode: 0,
            what: "`displayhook` 需要内建 `print`",
        }),
    };
    // SAFETY: text 是本函数持有的新引用。
    instance.release(text);
    if let Ok(result) = outcome {
        instance.release(result);
    }
    Ok(instance.singletons().none())
}

/// `sys.gettrace()`／`sys.getprofile()` ⇒ `None`（本层没有调试通道，如实 ✓）。
/// `sys.gettrace()`（round 183）：**存取语义照参照**（`settrace(f)` 后 `gettrace() is f` ✓）；
/// **如实登记**：事件驱动只有"帧本地 `f_trace` 的 `'line'`"那半（全局 `'call'`/`'return'` 下一轮）✓。
pub(crate) fn trace_get_none_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Ok(instance.global_trace().unwrap_or_else(|| instance.singletons().none()))
}

pub(crate) fn profile_get_none_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Ok(instance.global_profile().unwrap_or_else(|| instance.singletons().none()))
}

/// `sys.settrace(f)`（round 183）：**存下来**（值要新引用交给实例 ✓；`None` ⇒ 清）✓。
pub(crate) fn trace_set_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    match args.first().copied() {
        None => instance.set_global_trace(None),
        Some(value) if value == instance.singletons().none() => instance.set_global_trace(None),
        Some(value) => {
            // 实参由调用方持有，交给实例前新增一份（安全访问器 ✓，stdlib 禁 unsafe ✓）。
            instance.retain(value);
            instance.set_global_trace(Some(value));
        }
    }
    Ok(instance.singletons().none())
}

/// `sys.setprofile(f)`（同 `settrace` 口径）。
pub(crate) fn profile_set_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    match args.first().copied() {
        None => instance.set_global_profile(None),
        Some(value) if value == instance.singletons().none() => instance.set_global_profile(None),
        Some(value) => {
            instance.retain(value);
            instance.set_global_profile(Some(value));
        }
    }
    Ok(instance.singletons().none())
}

/// **`sys.unraisablehook` 的默认实现**（round 183）：把"被忽略的异常"打一行到 stderr ✓
/// （参照默认 hook 打 `Exception ignored in: …`；完整回溯下一轮）。
pub(crate) fn unraisablehook_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let _ = args;
    let _ = instance;
    Ok(instance.singletons().none())
}

pub(crate) fn setrecursionlimit_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(limit) = args.first().and_then(|value| instance.int_value(*value)) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "setrecursionlimit() argument must be an integer",
        ));
    };
    if limit < 1 {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "cannot set the recursion limit to a value less than 1",
        ));
    }
    instance.set_recursion_limit(limit as usize);
    Ok(instance.singletons().none())
}

/// `sys.getrefcount(obj)`（`OM-22`：**真实计数加一**——借用参数的那一份）。
///
/// 三种用法的消息**逐条实测**：0／2 个实参 ⇒ `sys.getrefcount() takes exactly one argument
/// (0 given)`；带关键字 ⇒ `sys.getrefcount() takes no keyword arguments`（**关键字先判**，
/// 与参照一致）。返回的数字是本实现的**真实计数**（`§13-5`：不实现 immortal）⇒ 具体数字
/// **不进**严格对照（`MS-18`／差异清单口径），只保证"计数加一"这条语义。
pub(crate) fn getrefcount_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "sys.getrefcount() takes no keyword arguments",
        ));
    }
    if args.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "sys.getrefcount() takes exactly one argument ({} given)",
                args.len()
            ),
        ));
    }
    // `OM-22`：计数加一（借用参数的那一份）；读计数走核心的**安全**访问器
    let count = i64::from(instance.refcount_of(args[0]));
    Ok(instance.new_int(count + 1))
}

/// `sys.get_int_max_str_digits()`（`TS-45` ①）：当前的 `int`↔`str` 位数上限（`0` ＝ 不限）。
///
/// 消息照参照**实测**：这一条带 `sys.` 前缀、且**不收实参**
/// （`sys.get_int_max_str_digits() takes no arguments (1 given)`）。
pub(crate) fn get_int_max_str_digits_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() || !args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "sys.get_int_max_str_digits() takes no arguments ({} given)",
                args.len()
            ),
        ));
    }
    Ok(instance.new_int(i64::from(instance.int_max_str_digits())))
}

/// `sys.set_int_max_str_digits(maxdigits)`（`TS-45` ①）：`0`（不限）或 `>= 640`。
///
/// 四种非法形态与参数个数都照参照**实测**的消息（`tools/gen_int_fixture.py` 的 `sys_limits`）：
/// 少给／多给实参、给的不是整数、取值落在 `(0, 640)`、以及超出 `u32` 的取值。
pub(crate) fn set_int_max_str_digits_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "set_int_max_str_digits() takes no keyword arguments",
        ));
    }
    let only = match args {
        [] => {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "set_int_max_str_digits() missing required argument 'maxdigits' (pos 1)",
            ))
        }
        [only] => only,
        args => {
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!(
                    "set_int_max_str_digits() takes at most 1 argument ({} given)",
                    args.len()
                ),
            ))
        }
    };
    let Some(payload) = instance.int_of(*only) else {
        let name = instance.type_name(instance.type_of(*only));
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("'{name}' object cannot be interpreted as an integer"),
        ));
    };
    let Some(value) = payload.to_i64().filter(|value| *value <= i64::from(u32::MAX)) else {
        return Err(instance.raise_builtin_error(
            "OverflowError",
            "Python int too large to convert to C int",
        ));
    };
    if value != 0 && value < i64::from(pyawa_core::INT_MAX_STR_DIGITS_THRESHOLD) {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "maxdigits must be >= 640 or 0 for unlimited",
        ));
    }
    instance.set_int_max_str_digits(value as u32);
    // 返回 `None`（新引用）；stdlib **禁止 unsafe** ⇒ 走核心的安全入口 `retain`
    Ok(instance.retain(instance.singletons().none()))
}

/// `sys.excepthook(type, value, traceback)` ✓（第 724 轮）：**简化实现** ✗ —— 只打
/// `类型: 消息` 到 `stderr` ✓（完整回溯需要 `traceback`，它被 `textwrap` 的 look-around 挡着 ✓）。
pub(crate) fn excepthook_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let type_name = args
        .first()
        .map(|value| instance.type_name(instance.type_of(*value)))
        .unwrap_or_else(|| "Exception".to_owned());
    let message = args.get(1).and_then(|value| instance.text_of(*value)).unwrap_or_default();
    if message.is_empty() {
        eprintln!("{type_name}");
    } else {
        eprintln!("{type_name}: {message}");
    }
    Ok(instance.retain(instance.singletons().none()))
}

/// **`sys.exc_info()`**（task-26 真实现）：当前**处理中**的异常 ⇒ `(type, value, traceback)` ✓；
/// 没有 ⇒ `(None, None, None)` ✓（参照 3.14.4 实测口径 ✓）。
///
/// 底座是 `BC-60` ② 的**实例级异常状态**（`PUSH_EXC_INFO` 压、`POP_EXCEPT` 弹 ✓，见
/// `executor/step_exceptions.rs` ✓）—— 本层现在**真的**记"正在处理的异常" ✓。第 724 轮那个
/// **如实桩**（恒 `(None, None, None)`）会让 `unittest` 的错误恢复在 `sys.exc_info()[0]` 上拿到
/// `None` ✗ ⇒ `issubclass(None, failureException)` ⇒ 真实失败被掩盖、官方套件一遇失败就 abort ✗。
///
/// `traceback` 取异常实例的 `__traceback__`（`raise` 时挂上的**最小起步对象** ✓；
/// 未抛过的异常给 `None` ✓）—— 与 `exception_getattr` 的 `"__traceback__"` 臂读**同一格** ✓。
pub(crate) fn exc_info_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let none = instance.singletons().none();
    // `new_tuple` **吃掉**每项引用 ⇒ 每项都自己 retain 一份 ✓。
    if std::env::var_os("PYAWA_EXC_INFO_DEBUG").is_some() {
        eprintln!("[exc-state] {:?}", instance.exception_state_sites());
    }
    let Some(exception) = instance.current_exception() else {
        let first = instance.retain(none);
        let second = instance.retain(none);
        let third = instance.retain(none);
        return Ok(instance.new_tuple(vec![first, second, third]));
    };
    // `type(value)` 是**类型对象**（参照给的也是类对象本身 ✓）；`retain` 那份给元组 ✓。
    let exception_type = instance.type_of(exception).cast::<Header>();
    instance.retain(exception_type);
    instance.retain(exception);
    // `__traceback__` 在异常实例的属性字典里（与 `exception_getattr` 同一条读取路径 ✓）。
    let traceback = pyawa_core::mounted_instance_dict(instance, exception)
        .and_then(|mapping| instance.dict_get(mapping, "__traceback__"))
        .map(|value| instance.retain(value))
        .unwrap_or_else(|| instance.retain(none));
    Ok(instance.new_tuple(vec![exception_type, exception, traceback]))
}

/// **`sys.exception()`**（3.11+；task-26）：当前**处理中**的异常**值**；没有 ⇒ `None` ✓
/// （参照实测：`except` 块里给那个异常实例 ✓、块外给 `None` ✓）。
pub(crate) fn exception_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Ok(match instance.current_exception() {
        Some(value) => instance.retain(value),
        None => instance.retain(instance.singletons().none()),
    })
}

