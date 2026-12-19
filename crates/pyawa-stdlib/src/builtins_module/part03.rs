// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub(crate) fn chr_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error("TypeError", "chr() takes no keyword arguments"));
    }
    if args.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("chr() takes exactly one argument ({} given)", args.len()),
        ));
    }
    let value = args[0];
    let Some(code) = instance.int_value(value) else {
        let message = format!(
            "'{}' object cannot be interpreted as an integer",
            type_name(instance, value)
        );
        return Err(instance.raise_builtin_error("TypeError", &message));
    };
    let Some(code_point) = u32::try_from(code).ok().filter(|point| *point <= 0x10FFFF) else {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "chr() arg not in range(0x110000)",
        ));
    };
    // **单码点 WTF-8 构造**（P3-38 S2a-2）：参照允许**孤立代理** 0xD800–0xDFFF
    // （`chr(0xD800)` ⇒ `'\ud800'`、len 1、`ord` 回 55296 ✓）；合法标量的 WTF-8 字节就是
    // UTF-8 ⇒ `new_str_wtf8` 走 UTF-8 表示（**零行为改动** ✓）。
    let mut bytes = Vec::with_capacity(4);
    if pyawa_core::wtf8::encode_code_point(code_point, &mut bytes).is_err() {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "chr() arg not in range(0x110000)",
        ));
    }
    instance.new_str_wtf8(&bytes).ok_or_else(|| {
        // 单码点一定合法 ⇒ 不该发生；真发生也如实报范围错误，不造有损串。
        instance.raise_builtin_error("ValueError", "chr() arg not in range(0x110000)")
    })
}

/// `bin`／`oct`／`hex` 的共同实现（`base` 是 2／8／16，前缀照参照实现）。
pub(crate) fn radix_native(
    instance: &Instance,
    name: &str,
    base: u32,
    args: &[NonNull<Header>],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, name, args, 1)?;
    let value = args[0];
    let integer = match instance.int_value(value) {
        Some(integer) => integer,
        None => {
            let message = format!(
                "'{}' object cannot be interpreted as an integer",
                type_name(instance, value)
            );
            return Err(instance.raise_builtin_error("TypeError", &message));
        }
    };
    let sign = if integer < 0 { "-" } else { "" };
    let magnitude = integer.unsigned_abs();
    let digits = match base {
        2 => format!("{magnitude:b}"),
        8 => format!("{magnitude:o}"),
        _ => format!("{magnitude:x}"),
    };
    let prefix = match base {
        2 => "0b",
        8 => "0o",
        _ => "0x",
    };
    Ok(instance.new_str(&format!("{sign}{prefix}{digits}")))
}

/// `bin(x)`：`bin(-5)` ⇒ `'-0b101'`；`bin(True)` ⇒ `'0b1'`。
pub(crate) fn bin_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    radix_native(instance, "bin", 2, args)
}

/// `oct(x)`：`oct(8)` ⇒ `'0o10'`。
pub(crate) fn oct_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    radix_native(instance, "oct", 8, args)
}

/// `hex(x)`：`hex(1.5)` ⇒ `'float' object cannot be interpreted as an integer`。
pub(crate) fn hex_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    radix_native(instance, "hex", 16, args)
}

/// `callable(x)`：**有 `call` 槽就返回 `True`**（`OM-11`），否则 `False`。
/// **`aiter(obj)`**（round 231）：照参照等价于 `type(obj).__aiter__(obj)` ✓。
pub(crate) fn aiter_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "aiter", args, 1)?;
    let Some(method) = instance.attribute_optional_of(args[0], "__aiter__")? else {
        let name = type_name(instance, args[0]);
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("'{name}' object is not an async iterable"),
        ));
    };
    let outcome = pyawa_core::executor::call::call_value(instance, method, &[], &[]);
    instance.release(method);
    outcome
}

/// **`anext(iterator[, default])`**（round 231）：照参照等价于 `type(it).__anext__(it)` ✓
/// （返回值是 **awaitable**，由调用方 `await` ✓）。
/// **如实说** ✗：带 `default` 的那一形态目前**不拦截 `StopAsyncIteration`**（只在 await 时才抛，
/// 本函数已经返回了 awaitable ✗）——`Lib` 里目前只有无 default 的用法（`contextlib.py` ✓）。
pub(crate) fn anext_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "anext", args, 1)?;
    let Some(method) = instance.attribute_optional_of(args[0], "__anext__")? else {
        let name = type_name(instance, args[0]);
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("'{name}' object is not an async iterator"),
        ));
    };
    let outcome = pyawa_core::executor::call::call_value(instance, method, &[], &[]);
    instance.release(method);
    outcome
}

pub(crate) fn callable_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "callable", args, 1)?;
    let value = args[0];
    Ok(instance.new_bool(instance.is_callable(value)))
}

/// `isinstance(x, T)`：`T` 可以是类型，也可以是类型的元组。
///
/// 实测：`isinstance(1, 5)` ⇒
/// `isinstance() arg 2 must be a type, a tuple of types, or a union`。
/// **`isinstance` 的 ABC 快速通道**（round 73）：`collections.abc` 的 `__instancecheck__` 是纯
/// Python（两个 `WeakSet` 查缓存 ＋ `__subclasshook__`），本层每次 ~45 µs ⇒ 用"ABC 失效计数"做键
/// 缓存结果 ✓。只对**元类恰是 `ABCMeta`** 的类启用 ✓（自定义元类的 `__instancecheck__` 可能有
/// 副作用 ⇒ 不缓存 ✗）。
pub(crate) fn isinstance_abc_fast(
    instance: &Instance,
    subject: NonNull<Header>,
    class: NonNull<Header>,
) -> Result<Option<bool>, ExecError> {
    let Some(cls) = instance.as_type(class) else {
        return Ok(None);
    };
    let Some(abcmeta) = instance.type_named("ABCMeta") else {
        return Ok(None);
    };
    if instance.type_of(class) != abcmeta {
        return Ok(None);
    }
    // `ABCMeta._abc_invalidation_counter`（类属性，经元类查到）——register 时 ＋1 ✓。
    let Some(counter_object) = instance.attribute_optional_of(class, "_abc_invalidation_counter")?
    else {
        return Ok(None);
    };
    let counter = instance
        .int_of(counter_object)
        .and_then(|value| value.to_i64())
        .unwrap_or(0) as u64;
    instance.release(counter_object);
    let subject_type = instance.type_of(subject);
    let key = (cls.as_ptr() as usize, subject_type.as_ptr() as usize, counter);
    if let Some(cached) = instance.isinstance_cache_get(key) {
        return Ok(Some(cached));
    }
    // 未命中 ⇒ 走 Python 的 `__instancecheck__`（带回值）✓。
    let Some(method) = instance.attribute_optional_of(class, "__instancecheck__")? else {
        return Ok(None);
    };
    instance.retain(subject);
    let outcome = pyawa_core::executor::call_value(instance, method, &[subject], &[]);
    instance.release(method);
    let returned = match outcome {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let matched = pyawa_core::executor::truthiness_public(instance, returned, 0)?;
    instance.release(returned);
    instance.isinstance_cache_put(key, matched);
    Ok(Some(matched))
}

pub(crate) fn isinstance_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "isinstance", args, 2)?;
    let subject = args[0];
    if let Some(matched) = isinstance_abc_fast(instance, subject, args[1])? {
        return Ok(instance.new_bool(matched));
    }
    let matches = type_matches(instance, subject, args[1], "isinstance")?;
    Ok(instance.new_bool(matches))
}

/// `issubclass(T, U)`：`bool` 是 `int` 的子类，反向不是。
///
/// 实测：`issubclass(1, int)` ⇒ `issubclass() arg 1 must be a class`。
pub(crate) fn issubclass_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "issubclass", args, 2)?;
    let subject = args[0];
    // 注意：`issubclass(T, U)` 的**主题类型是 `T` 自己**（不是 `type_of(T)`，那是 `type`）
    let subject_type = match instance.as_type(subject) {
        Some(ty) => ty,
        None => {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "issubclass() arg 1 must be a class",
            ))
        }
    };
    let matches = type_matches_against(instance, subject, subject_type, args[1], "issubclass")?;
    Ok(instance.new_bool(matches))
}

/// `isinstance` 的判定：`T` 是类型 ⇒ 直接比；是元组 ⇒ 逐个比。
pub(crate) fn type_matches(
    instance: &Instance,
    subject: NonNull<Header>,
    expected: NonNull<Header>,
    caller: &str,
) -> Result<bool, ExecError> {
    let subject_type = instance.type_of(subject);
    type_matches_against(instance, subject, subject_type, expected, caller)
}

/// 判定"某个类型是不是 `expected` 描述的类型（或之一）"。
pub(crate) fn type_matches_against(
    instance: &Instance,
    subject: NonNull<Header>,
    subject_type: NonNull<pyawa_core::TypeObject>,
    expected: NonNull<Header>,
    caller: &str,
) -> Result<bool, ExecError> {
    // **`array.array` 的惰性虚拟子类注册**（round 226）：参照里 `array.array` 被注册成
    // `MutableSequence` ✓（`test_collections.TestCollectionABCs.test_MutableSequence` ✓）。
    // `array` 模块 `build` 的时机太早（`collections.abc` 是**包**，桥未接包导入 ✗）⇒
    // 第一次被问到时补一次；失败不致命（保持"未注册"语义 ✓）。
    if instance.type_name(subject_type) == "array" {
        static ARRAY_REGISTER_TRIED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        if ARRAY_REGISTER_TRIED.get().is_none() {
            if let Some(target) = instance.as_type(expected) {
                let target_name = instance
                    .attribute_optional_of(target.cast::<Header>(), "__name__")?
                    .and_then(|name| instance.text_of(name))
                    .unwrap_or_default()
                    .to_owned();
                if target_name == "MutableSequence" {
                    if let Some(register) =
                        instance.attribute_optional_of(target.cast::<Header>(), "register")?
                    {
                        let subclass = subject_type.cast::<Header>();
                        // SAFETY: subject_type 由注册表持有、存活。
                        if let Ok(result) = pyawa_core::executor::call::call_value(
                            instance,
                            register,
                            &[subclass],
                            &[],
                        ) {
                            instance.release(result);
                        }
                        instance.release(register);
                        let _ = ARRAY_REGISTER_TRIED.set(());
                    }
                }
            }
        }
    }
    if let Some(target) = instance.as_type(expected) {
        // **元类钩子优先** ✓（第 722 轮）：参照的 `isinstance`／`issubclass` 走
        // `type(U).__instancecheck__`／`__subclasscheck__` ✓ —— `Lib/_py_abc.py:92/108` 正是 ABC 的
        // **虚拟子类注册**那一套（`Sequence.register(list)` 之后 `isinstance([1], Sequence)` 要为真 ✓）。
        // 普通类没有这两个名字 ⇒ `None` ⇒ 照旧走下面的**结构判定** ✓。
        let hook = if caller == "isinstance" { "__instancecheck__" } else { "__subclasscheck__" };
        if let Some(verdict) = call_type_hook(instance, target.cast::<Header>(), hook, subject)? {
            return Ok(verdict);
        }
        return Ok(instance.is_subtype(subject_type, target));
    }
    if let Some(items) = instance.tuple_items(expected) {
        for item in items {
            if type_matches_against(instance, subject, subject_type, item, caller)? {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    let message = format!("{caller}() arg 2 must be a type, a tuple of types, or a union");
    Err(instance.raise_builtin_error("TypeError", &message))
}

/// 问**元类钩子** ✓（`__instancecheck__`／`__subclasscheck__`）：有就调、`None` ＝ 没有这个钩子 ✓。
///
/// **口径照参照** ✓（task-25 ④ 顺带修 ✗）：CPython 的 `PyObject_IsInstance` 走的是
/// **`type(U).__instancecheck__`** ✓（`_PyObject_LookupSpecial(U, …)` ＝ 在 `type(U)` 上找、
/// 再 `descr.__get__(U, type(U))` 绑到 `U` ✓）—— 先前在 **`U` 自己的 MRO** 上找 ✗
/// ⇒ `isinstance(arg, _SpecialForm)`（`U` 是**类** ✓）把 `_SpecialForm` 自己命名的
/// `__instancecheck__(self, obj)` 取成**未绑定**函数 ✗ ⇒ 调用只带一个实参 ⇒
/// `TypeError: __instancecheck__() missing 1 required positional argument: 'obj'` ✓
/// （`Lib/typing.py:210` 的 `isinstance(arg, _SpecialForm)` 就卡这 ✓）。
///
/// 绑定形态：拿到的若是**函数／原生**（未绑定 ✓）⇒ 调用时把 `U` 作为第一个实参补上 ✓；
/// 拿到**方法**（已绑定 ✓）⇒ 只传 `subject` ✓。
pub(crate) fn call_type_hook(
    instance: &Instance,
    target: NonNull<Header>,
    hook: &str,
    subject: NonNull<Header>,
) -> Result<Option<bool>, ExecError> {
    // **元类**：`type(U)` ✓。
    let metaclass = instance.type_of(target).cast::<Header>();
    // **快路径：先在类型字典里看有没有这个钩子** ✓（`P3-41` round 40 修 ✗）：
    // 绝大多数类是普通类（元类就是 `type`）⇒ 没有 `__instancecheck__`／`__subclasscheck__` ✓。
    // 先前直接 `attribute_optional_of` ⇒ 缺失时**内部造 `AttributeError`** ⇒ 本层异常对象带
    // 回溯捕获 ⇒ 单次 `isinstance` **5.4 ms** ✗（实测 `test_userstring` 的
    // `isinstance(sub, UserString)` 每个 5 ms、整个测试文件因此跑不完 ✓）。
    // 类型字典查不到 ⇒ 直接判"没有钩子"（与 `attribute_optional_of` 同结果，但没有异常成本 ✓）。
    let metaclass_type = metaclass.cast::<pyawa_core::TypeObject>();
    if instance.type_lookup(metaclass_type, hook).is_none() {
        return Ok(None);
    }
    let Some(callable) = instance.attribute_optional_of(metaclass, hook)? else {
        return Ok(None);
    };
    let callable_type = instance.type_name(instance.type_of(callable));
    let result = if callable_type == "method" {
        pyawa_core::executor::call::call_value(instance, callable, &[subject], &[])?
    } else {
        // 未绑定：补 `U` 当第一个实参 ✓（借用 ⇒ 调用机制自己 retain ✓）。
        pyawa_core::executor::call::call_value(instance, callable, &[target, subject], &[])?
    };
    let verdict = instance.truth_of(result);
    instance.release(result);
    Ok(Some(verdict))
}

/// `repr(x)`：走 `OM-11` 的 `repr` 槽（`TS-44` 的口径）。
/// `id(object)`（第 581 轮）：对象的**身份**＝它的地址 ✓（参照语义：同一对象恒定 ✓、不同对象不同 ✓）。
///
/// **如实范围** ✗：参照把它当"生命周期内唯一且不复用"的编号 ✓，我们是**直接给地址** ✓ ⇒
/// 对象释放后地址可能被复用 ✗（参照也不保证跨生命周期稳定 ✓，故差别只在"复用后可能与旧值相同" ✗）。
pub(crate) fn id_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    // 参照：`id(1, x=1)` ⇒ `TypeError: id() takes no keyword arguments` ✓（round 63）。
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "id() takes no keyword arguments",
        ));
    }
    need_args(instance, "id", args, 1)?;
    Ok(instance.new_int(args[0].as_ptr() as usize as i64))
}

/// `eval(源码, 命名空间)`（**最小实现** ✓，第 616 轮）：只支持**带命名空间**的形态 ✓
///（`eval` 拿不到调用者帧 ✗ —— 我们只接了 `sys._getframe(0)` ✓）；无命名空间时如实报错 ✓，不假装 ✓。
pub(crate) fn eval_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(first) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "eval() missing required argument 'source' (pos 1)",
        ));
    };
    let (globals, locals, locals_owned, globals_owned) = resolve_namespaces(
        instance,
        args.get(1).copied(),
        args.get(2).copied(),
        "eval",
    )?;
    let result = if pyawa_core::is_code_object(instance, first) {
        // **code 对象分支**（task-43）：`eval(compile(src, f, "eval"), globals)` ✓。
        pyawa_core::eval_code_public(instance, first, globals, locals)
    } else if let Some(source) = instance.text_of(first) {
        pyawa_core::eval_source_public(instance, source, globals, locals)
    } else {
        Err(instance.raise_builtin_error(
            "TypeError",
            "eval() arg 1 must be a string, bytes or code object",
        ))
    };
    if locals_owned {
        instance.release(locals);
    }
    if let (Some(globals), true) = (globals, globals_owned) {
        instance.release(globals);
    }
    result
}

/// **`exec(source, globals=None, locals=None)`** ✓（task-20 第 3 轮；task-43 补齐 code 对象与
/// 隐式命名空间）：`Lib/dataclasses.py::_create_fn` 一族靠它把**生成的源码**跑起来 ✓。
pub(crate) fn exec_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "exec", args, 1)?;
    let Some(first) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "exec() missing required argument 'source' (pos 1)",
        ));
    };
    let (globals, locals, locals_owned, globals_owned) = resolve_namespaces(
        instance,
        args.get(1).copied(),
        args.get(2).copied(),
        "exec",
    )?;
    let result = if pyawa_core::is_code_object(instance, first) {
        // **code 对象分支**（task-43）：`exec(compile(src, f, "exec"), globals, locals)` ✓。
        pyawa_core::exec_code_public(instance, first, globals, locals)
    } else if let Some(source) = instance.text_of(first) {
        instance.exec_source(source, globals, locals)
    } else {
        Err(instance.raise_builtin_error(
            "TypeError",
            "exec() arg 1 must be a string, bytes or code object",
        ))
    };
    if locals_owned {
        instance.release(locals);
    }
    if let (Some(globals), true) = (globals, globals_owned) {
        instance.release(globals);
    }
    result
}

/// **`eval`／`exec` 的 (globals, locals) 解析**（task-43）：`None` 单例与"没给"等价 ✓；
/// 只给 `globals` ⇒ `locals` 就是它 ✓；都没给 ⇒ 用**调用者帧**的 globals／`f_locals` 快照 ✓
/// （`f_back` 链接好后这条路才成立 ✓）。返回值里两个 bool 表示"这两份要不要本函数归还" ✓。
pub(crate) fn resolve_namespaces(
    instance: &Instance,
    globals_arg: Option<NonNull<Header>>,
    locals_arg: Option<NonNull<Header>>,
    what: &str,
) -> Result<(Option<NonNull<Header>>, NonNull<Header>, bool, bool), ExecError> {
    let none = instance.singletons().none();
    let explicit_globals = globals_arg.filter(|value| *value != none);
    let explicit_locals = locals_arg.filter(|value| *value != none);
    let check_dict = |value: NonNull<Header>| -> Result<(), ExecError> {
        if instance.dict_entries(value).is_none() {
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("{what}: locals 目前只收 dict"),
            ));
        }
        Ok(())
    };
    // **`exec`／`eval` 往 globals 注入 `__builtins__`**（round 114，照参照 `_PyFrame_Init`）：globals 里没有
    // 这一格 ⇒ 塞进**当前内建名字空间**（`instance.builtins()` 的 dict；借用口径 ⇒ 无需额外 incref ✓）。
    // `test_descrtut` 的 `exec("x = 3; print(x)", a)` 之后 `sorted(a.keys())` 期望含 `'__builtins__'` ✓。
    let ensure_builtins = |globals: Option<NonNull<Header>>| {
        if let Some(globals) = globals {
            if instance.dict_get(globals, "__builtins__").is_none() {
                if let Some(builtins) = instance.builtins() {
                    instance.dict_set(globals, "__builtins__", builtins);
                }
            }
        }
    };
    ensure_builtins(explicit_globals);
    let resolved: (Option<NonNull<Header>>, NonNull<Header>, bool, bool) =
        match (explicit_globals, explicit_locals) {
            (Some(globals), Some(locals)) => {
                check_dict(locals)?;
                Ok::<_, ExecError>((Some(globals), locals, false, false))
            }
            (Some(globals), None) => Ok::<_, ExecError>((Some(globals), globals, false, false)),
            (None, Some(locals)) => {
                check_dict(locals)?;
                let (implicit_globals, implicit_locals) = pyawa_core::implicit_namespaces(instance);
                instance.release(implicit_locals);
                let globals_owned = implicit_globals.is_some();
                Ok::<_, ExecError>((implicit_globals, locals, false, globals_owned))
            }
            (None, None) => {
                let (globals, locals) = pyawa_core::implicit_namespaces(instance);
                let globals_owned = globals.is_some();
                Ok::<_, ExecError>((globals, locals, true, globals_owned))
            }
        }?;
    ensure_builtins(resolved.0);
    Ok(resolved)
}

/// **`ascii(obj)`** ✓（task-19 第 3 轮 ✓）：参照口径 ＝ **`repr(obj)` 再把非 ASCII 转义** ✓
/// （实测 `ascii('é')` ⇒ `"'\\xe9'"` ✓、`ascii('中')` ⇒ `"'\\u4e2d'"` ✓、`ascii(1234)` ⇒ `'1234'` ✓）。
/// 不可打印字符那半边已由 `repr` 转好 ✓（`repr('\u200b')` ⇒ `'\\u200b'` ✓，这里只补**可打印非 ASCII** ✓）。
pub(crate) fn ascii_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "ascii", args, 1)?;
    let repr = instance.object_repr(args[0])?;
    let mut out = String::with_capacity(repr.len());
    for character in repr.chars() {
        if character.is_ascii() {
            out.push(character);
            continue;
        }
        let code = character as u32;
        if code <= 0xFF {
            out.push_str(&format!("\\x{code:02x}"));
        } else if code <= 0xFFFF {
            out.push_str(&format!("\\u{code:04x}"));
        } else {
            out.push_str(&format!("\\U{code:08x}"));
        }
    }
    Ok(instance.new_str(&out))
}

/// **`format(value, format_spec='')`**（round 97）。
///
/// 口径：`spec` 空 ⇒ `str(value)` ✓；否则先走对象的 `__format__` ✓；没有就用**本函数的整数格式化**
/// （`d/o/x/X/b` ＋ 填充/对齐/宽度/正负号 ✓ —— `test_tempfile` 只要 `'03o'` ✓）。
/// **如实记** ✗：浮点/千分位/精度等复杂格式未在本地实现（有 `__format__` 的对象走它 ✓）。
pub(crate) fn format_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(value) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "format() missing required argument 'value' (pos 1)",
        ));
    };
    let spec = args
        .get(1)
        .copied()
        .or_else(|| {
            kwargs.iter().find_map(|(key, value)| {
                instance
                    .text_of(*key)
                    .filter(|text| *text == "format_spec")
                    .map(|_| *value)
            })
        })
        .and_then(|value| instance.text_of(value))
        .unwrap_or("")
        .to_owned();
    // **宿主对象**：统一协议入口（宿主 `getattr_fn` 优先；`attribute_optional_of` 会先命中
    // `object.__format__` 的默认实现而永远走不到宿主回退）。
    if instance.has_host_object_ops(value) {
        let spec_value = instance.new_str(&spec);
        let outcome = instance.call_protocol_method(value, "__format__", &[spec_value]);
        instance.release(spec_value);
        if let Ok(Some(result)) = outcome {
            return Ok(result);
        }
    }
    // **属性通道唯一入口**（`PLAN` §12.12 机检）：空 spec 也必须先问 `__format__`（宿主
    // `getattr_fn` 可能就是唯一实现）；只有"内建数值/int 快路"保留原位（等价测试在 stdlib）。
    if let Some(result) = pyawa_core::executor::format::call_format_dunder(instance, value, &spec)? {
        return Ok(result);
    }
    if !spec.is_empty() {
        if let Some(number) = instance.int_of(value).and_then(|number| number.to_i64()) {
            if let Some(text) = format_int_spec(&spec, number) {
                return Ok(instance.new_str(&text));
            }
        }
        // 不认识的 spec：如实退回 `str(value)`（比抛未实现更接近"可用"；复杂面另记 ✓）。
    }
    let str_type = instance.type_named("str").expect("str 已登记");
    pyawa_core::executor::call::call_value(instance, str_type.cast(), &[value], &[])
}

/// **整数格式化**（`format(value, spec)` 的本地实现）：`fill/align/sign/0/width/type` ✓。
pub(crate) fn format_int_spec(spec: &str, number: i64) -> Option<String> {
    let chars: Vec<char> = spec.chars().collect();
    let mut position = 0usize;
    let mut fill: Option<char> = None;
    let mut align: Option<char> = None;
    if chars.len() >= 2 && matches!(chars[1], '<' | '>' | '^' | '=') {
        fill = Some(chars[0]);
        align = Some(chars[1]);
        position = 2;
    } else if chars.first().is_some_and(|first| matches!(first, '<' | '>' | '^' | '=')) {
        align = Some(chars[0]);
        position = 1;
    }
    let mut sign: Option<char> = None;
    if chars.get(position).is_some_and(|c| matches!(c, '+' | '-' | ' ')) {
        sign = Some(chars[position]);
        position += 1;
    }
    let mut zero = false;
    if chars.get(position) == Some(&'0') {
        zero = true;
        position += 1;
    }
    let mut width = 0usize;
    while let Some(digit) = chars.get(position).and_then(|c| c.to_digit(10)) {
        width = width * 10 + digit as usize;
        position += 1;
    }
    let kind = chars.get(position).copied().unwrap_or('d');
    if position + 1 < chars.len() {
        return None;
    }
    let magnitude = number.unsigned_abs();
    let body = match kind {
        'd' | 'n' => magnitude.to_string(),
        'b' => format!("{magnitude:b}"),
        'o' => format!("{magnitude:o}"),
        'x' => format!("{magnitude:x}"),
        'X' => format!("{magnitude:X}"),
        'c' => char::from_u32(magnitude as u32)?.to_string(),
        _ => return None,
    };
    let prefix = if number < 0 {
        "-".to_owned()
    } else {
        match sign {
            Some('+') => "+".to_owned(),
            Some(' ') => " ".to_owned(),
            _ => String::new(),
        }
    };
    let padding = width.saturating_sub(prefix.chars().count() + body.chars().count());
    let fill_char = fill.unwrap_or(if zero { '0' } else { ' ' });
    let effective_align = align.unwrap_or(if zero { '=' } else { '>' });
    let separator: String = core::iter::repeat(fill_char).take(padding).collect();
    Some(match effective_align {
        '=' => format!("{prefix}{separator}{body}"),
        '<' => format!("{prefix}{body}{separator}"),
        '^' => {
            let left = padding / 2;
            let right = padding - left;
            let left_fill: String = core::iter::repeat(fill_char).take(left).collect();
            let right_fill: String = core::iter::repeat(fill_char).take(right).collect();
            format!("{left_fill}{prefix}{body}{right_fill}")
        }
        _ => format!("{separator}{prefix}{body}"),
    })
}

pub(crate) fn repr_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "repr", args, 1)?;
    // `OM-11` 扩之后 `repr` 槽能表达失败 ⇒ 如实上抛（如 `TS-45` ①的位数上限）
    let text = instance.object_repr(args[0])?;
    Ok(instance.new_str(&text))
}

/// `iter(object)`（第 142 轮）：走执行器**同一处** `iter_value` ✓（`iter(迭代器)` 返回它自己 ✓）。
pub(crate) fn iter_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "iter", args, 1)?;
    // **`iter(callable, sentinel)`**（round 85）：两参形态 ⇒ `callable_iterator` ✓
    // （先前忽略第二参、直接 `iter_object(callable)` ⇒ `TypeError: 'method' object is not iterable`
    // ⇒ `Lib/tokenize.py` 的 `iter(readline, b"")` 炸 ⇒ `inspect.signature` 的文本签名解析全挂 ✗）。
    if args.len() == 2 {
        // 参照：第一参必须可调用（`iter(1, 2)` ⇒ `TypeError: iter(v, w): v must be callable` ✓）。
        if !instance.is_callable(args[0]) {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "iter(v, w): v must be callable",
            ));
        }
        return Ok(instance.new_callable_iterator(args[0], args[1]));
    }
    if args.len() > 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("iter expected at most 2 arguments, got {}", args.len()),
        ));
    }
    instance.iter_object(args[0])
}

