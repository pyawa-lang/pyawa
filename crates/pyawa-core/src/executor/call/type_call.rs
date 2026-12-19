// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

/// 类型对象调用（`C(...)`／`type(x)`）：走 `new` 槽＋`__init__` 的构造协议。
pub(super) fn construct_type_callable(
    instance: &Instance,
    callable: NonNull<Header>,
    bound_self: Option<NonNull<Header>>,
    args: Vec<NonNull<Header>>,
    kwargs: Vec<(NonNull<Header>, NonNull<Header>)>,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    let mut _repr_arm: Option<ReprArmGuard<'_>> = None;

    // **`CALL` 的 `self` 槽：对"类调用"是第一个位置实参** ✓（第 279 轮真 bug 修 ✗）。
    // 参照的**装饰器**写法 `@property\ndef g(self): …` 产的是 `LOAD_NAME property; <函数>; CALL 0`
    // ✓ —— 那里**没有** `PUSH_NULL` ✓，函数落在 `self` 槽上 ✓，参照按 `property(g)` 解析 ✓
    //（实测 `dis` ✓）。先前这一支**丢掉** `bound_self` ✗ ⇒ `property(fget)` 的 `fget` 永远是 `None` ✗
    // ⇒ `@property` 描述的属性统统坏掉 ✗（与 `CHANGELOG` 里 `D.__new__(cls, a)` 报"缺 1 个实参"同源 ✓）。
    let mut args = args;
    if let Some(self_object) = bound_self {
        // 契约：`bound_self` 是**借用**（调用方持有）⇒ 为实参表新增一份 ✓
        // SAFETY: self_object 由调用方保证存活。
        unsafe { instance.incref_object(self_object.as_ptr()) };
        args.insert(0, self_object);
    }
    let class = callable.cast::<TypeObject>();
    // **A-4 P4**：`str(obj)` 的用户脚本 `__str__`（无则回退脚本 `__repr__`）⇒ 挂起；
    // 仅外层字节码 CALL 直命中内建 `str`、单实参、无关键字。
    if bound_self.is_none()
        && class == instance.singletons().str_type()
        && args.len() == 1
        && kwargs.is_empty()
        && outer_call_authorized(instance, callable)
        && instance.type_of(args[0]) != instance.singletons().str_type()
    {
        if let Some((dunder, this, dunder_name)) =
            text_dunder(instance, args[0], "__str__")
        {
            return suspend_text_call(
                instance, dunder, this, dunder_name, "__str__", args, kwargs, opcode,
            );
        }
        // **A-4 P4b-2**：`str(容器)` 同样允许 A-1 worklist 在元素 dunder 处挂起。
        if crate::builtin_objects::repr_worklist::inline_kind(instance, args[0]).is_some() {
            if let Some(caller) = instance.current_frame() {
                // SAFETY: caller 是正在执行本次调用的帧，存活。
                let frame = unsafe { &*caller.as_ptr().cast::<Frame>() };
                frame.set_native_plan_armed(true);
                _repr_arm = Some(ReprArmGuard { frame });
            }
        }
    }
    // **A-4 P2：自定义元类 `__call__`**（参照：`C(...)` → `type(C).__call__(C, *args, **kw)`）。
    // 只在"外层字节码 CALL 直接命中本类"时派发（`outer_call_authorized`）：元类 `__call__`
    // 里再走 `super().__call__` 的嵌套实例化不会被再次劫走（避免自递归）。
    if outer_call_authorized(instance, callable) {
        // SAFETY: callable 是存活对象。
        let metaclass = unsafe { callable.as_ref() }.ty();
        let custom_meta_call = instance
            .type_lookup_owner(metaclass, "__call__")
            .is_some_and(|(owner, _)| Some(owner) != instance.hot_type(HotId::Type));
        if custom_meta_call {
            if let Some(found) = attribute_lookup_swallowing(instance, callable, "__call__") {
                let (function, this) = match found {
                    Attribute::Method { function, this } => (function, this),
                    Attribute::Value(method) | Attribute::Owned(method) => (method, callable),
                };
                let _completion = CallCompletionGuard::install(
                    instance,
                    FrameCallCompletion::Result,
                );
                return call_callable(instance, function, Some(this), args, kwargs, opcode);
            }
        }
    }
    // SAFETY: class 由注册表持有。
    let new_slot = unsafe { class.as_ref() }.slots().new;
    // SAFETY: 类型名由注册表持有，存活。
    let class_name = unsafe { class.as_ref() }.name().to_owned();
    let Some(new_slot) = new_slot else {
        let message = format!("cannot create '{class_name}' instances");
        for argument in args {
            release(instance, argument);
        }
        for (key, value) in kwargs {
            release(instance, key);
            release(instance, value);
        }
        return Err(raise_builtin(instance, "TypeError", &message));
    };
    // **`bool(x=10)` ⇒ TypeError** ✓（round 47；参照 `bool() takes no keyword arguments`）。
    // 本层 `NewFn` 契约里没有关键字一路 ⇒ 关键字会被静默丢掉 ✗（`test_bool.test_keyword_args`
    // 钉住）。先只收 `bool`（参照里 `float`／`list` 同款、`int`／`str` 是另一句 TypeError，
    // 那些留给后续轮按类型收口 —— 别在这里一刀切 ✗）。
    // **`list(...)` 一族的关键字**（round 110）：参照 `list() takes no keyword arguments` ✓
    //（`test_list.test_keyword_args`／`test_keywords_in_subclass` 钉住：普通子类同罪；
    // 子类若**自己**定义了 `__init__`／`__new__`，关键字归用户代码 ⇒ 不在这一档拒绝 ✓）。
    let list_like = instance.hot_type(HotId::List)
        .is_some_and(|list_type| instance.is_subtype(class, list_type));
    let user_constructor = instance
        .type_lookup_owner(class, "__init__")
        .map(|(owner, _)| {
            Some(owner) != instance.hot_type(HotId::Object)
                && Some(owner) != instance.hot_type(HotId::List)
        })
        .unwrap_or(false)
        || instance
            .type_lookup_owner(class, "__new__")
            .map(|(owner, _)| {
                Some(owner) != instance.hot_type(HotId::Object)
                    && Some(owner) != instance.hot_type(HotId::List)
            })
            .unwrap_or(false);
    if list_like && !kwargs.is_empty() && !user_constructor {
        for argument in args {
            release(instance, argument);
        }
        for (key, value) in kwargs {
            release(instance, key);
            release(instance, value);
        }
        return Err(raise_builtin(
            instance,
            "TypeError",
            "list() takes no keyword arguments",
        ));
    }
    if class_name == "bool" && !kwargs.is_empty() {
        for argument in args {
            release(instance, argument);
        }
        for (key, value) in kwargs {
            release(instance, key);
            release(instance, value);
        }
        return Err(raise_builtin(
            instance,
            "TypeError",
            "bool() takes no keyword arguments",
        ));
    }
    // **覆写优先、槽兜底**（第 605 轮真 bug 修 ✗）：参照的 `type.__call__` 只做
    // `cls.__new__(cls, *args)` ✓ —— 槽只是"C 层默认实现" ✓ ⇒ 有 Python 级 `__new__` 覆写时
    // **不能先调槽** ✗（否则 `class N(int)` 覆写 `__new__(cls, value, name)` 时槽先吃全部实参 ✓
    // ⇒ `int_new` 的 `base` 收到 `"three"` ✗，`Lib/re/_constants.py:70` 实测同型 ✓）。
    // **"我们自己挂的默认 `__new__`"按原生函数指针认** ✓（第 410 轮，task-21 G2 ✓）：
    // 先前只与 `type.__new__`／`object.__new__` 比**对象指针** ✗ ⇒ 给 `int/str/float/bytes/`
    // `list/dict/set` 挂上"自己的构造实现"后会被当成**用户覆写** ✗ ⇒ 先调它、再调一次
    // `__init__` ⇒ 语义错 ✓。现在统一交给 `is_default_new` ✓（那一处是"哪些是我们挂的"的
    // **一处真相** ✓）。
    // **类体里的 `__new__` 已被 `type.__new__` 包成 `staticmethod`** ✓（第 411 轮，task-22 ✓）：
    // 取值/分派都要**剥开**它 ✓（参照的 `cls.__new__` 属性访问也是剥开的 ✓；直接调用
    // `staticmethod` 对象则报 `'staticmethod' object is not callable` ✓ —— 别把包装体当可调用 ✗）。
    let override_new = instance
        .type_lookup(class, "__new__")
        .map(|found| {
            if instance.type_name(instance.type_of(found)) == "staticmethod" {
                // SAFETY: 类型身份刚确认 ⇒ `StaticMethodObject` 载荷；内层函数由它持有，存活。
                unsafe { &*found.as_ptr().cast::<crate::builtin_objects::StaticMethodObject>() }
                    .function()
            } else {
                found
            }
        })
        .filter(|found| !crate::builtin_objects::is_default_new(instance, *found));
    // SAFETY: 槽位由类型提供，契约见 `NewFn`。
    let created_from_slot: Option<NonNull<Header>> = if override_new.is_none() {
        Some(match unsafe { new_slot(class, &args, instance) } {
        Ok(created) => created,
        // `OM-11` 扩（裁决）：失败由**槽位**给原因，这里**直接透传**（不再由调用点猜
        // "cannot create '<类名>' instances" 那句话）
        Err(error) => {
            for argument in args {
                release(instance, argument);
            }
            for (key, value) in kwargs {
                release(instance, key);
                release(instance, value);
            }
            return Err(error);
        }
        })
    } else {
        None
    };
    // **`__new__` 分派**（`OM-14` 的"子类分派槽位"里 Python 侧那一半）。
    //
    // 实测口径：
    // - `__new__` 只可能在**类字典**里（`object` 不带默认 `__new__`，故查到的一定是覆写）
    // - 它拿到 `(cls, *args, **kwargs)`；返回值**不是**本类实例时 `__init__` **不**被调用
    //   （实测：`__new__` 返回 `42` 时 `B()` 就是 `42`）
    // - 返回值是本类（或子类）实例时照常调 `__init__`，且 `__init__` **仍拿到原实参**
    //
    // 所有权：`call_callable` 是**转移**语义（它消耗实参表），所以给 `__new__` 的那一份
    // 要自己新增；原引用留给 `__init__`，没走到 `__init__` 就归还。
    // **`type.__new__` 不算** ✗（第 190 轮真 bug 修复 ✓）：上面那行注释写的口径是
    // "`__new__` 只可能在**类字典**里" ✓，但自从 `type` 的命名空间里挂上 `__new__`（第 179 轮 ✓）
    // 之后，这里的查找会**翻到"元类型那一层"** ✗ ⇒ 于是**任何** `C()` 都变成
    // `type.__new__(C)` ✓（**1 个实参** ✗）⇒ 而 `type.__new__` 要 ≥3 个 ⇒ 报
    // "实际 0 个" 一类的怪错 ✓（实测：`import os` 就撞它 ✓）。
    // ⇒ 与第 179 轮元类那条同款处理 ✓：**是我们挂的那个就跳过** ✓，走默认实例化 ✓。
    // **`type.__new__` 与 `object.__new__` 都不算** ✗（第 193 轮补上后一半 ✓）：参照的实例化走的是
    // **类型自己的 `new` 槽** ✓（`list.__new__` 是**它自己**的 ✓，不是 `object.__new__` ✓）⇒
    // 这两个"我们自己挂的"默认实现只应作为**属性**存在 ✓（`@object.__new__` 那类用法 ✓），
    // **不参与**实例化分派 ✓；否则内建类型一被构造就撞"多给了实参" ✗（实测十多条语料当场变红 ✓）。
    let created = if let Some(constructor) = override_new {
        let mut call_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len() + 1);
        // SAFETY: constructor 由类型字典持有；class 在注册表里；实参由调用方保证存活。
        unsafe {
            instance.incref_object(constructor.as_ptr());
            instance.incref_object(class.cast::<Header>().as_ptr());
        }
        call_args.push(class.cast::<Header>());
        for argument in args.iter().copied() {
            // SAFETY: 同上。
            unsafe { instance.incref_object(argument.as_ptr()) };
            call_args.push(argument);
        }
        let mut constructor_kwargs: Vec<(NonNull<Header>, NonNull<Header>)> =
            Vec::with_capacity(kwargs.len());
        for (key, value) in kwargs.iter().copied() {
            // SAFETY: 同上。
            unsafe {
                instance.incref_object(key.as_ptr());
                instance.incref_object(value.as_ptr());
            }
            constructor_kwargs.push((key, value));
        }
        // **构造器抛错 ⇒ 本次调用自己那份实参要还**（task-14 #f 同族真泄漏）：
        // `call_args`／`constructor_kwargs` 是给构造器的**新增**引用（转移给 `call_callable`
        // 由它按约归还 ✓），而**外层** `args`／`kwargs` 仍归本函数 ⇒ 先前 `?` 直接上抛，
        // 这两份没还 ⇒ 每失败一次漏一份（实测 `tuple(Plain())` ×2 千漏 2 千个 `Plain`：
        // `tuple_new_native` 不在 `is_default_new` 的名单里 ⇒ 走这条覆写支 ✓）。
        let created = match call_callable(
            instance,
            constructor,
            None,
            call_args,
            constructor_kwargs,
            opcode,
        ) {
            Ok(created) => created,
            Err(error) => {
                for argument in args.iter().copied() {
                    release(instance, argument);
                }
                for (key, value) in kwargs.iter().copied() {
                    release(instance, key);
                    release(instance, value);
                }
                return Err(error);
            }
        };
        // SAFETY: created 是新引用，存活。
        let is_instance = instance.is_subtype(unsafe { created.as_ref() }.ty(), class);
        if is_instance {
            if let Err(error) = reject_abstract_instantiation(instance, class, &class_name) {
                release(instance, created);
                for argument in args.iter().copied() {
                    release(instance, argument);
                }
                for (key, value) in kwargs.iter().copied() {
                    release(instance, key);
                    release(instance, value);
                }
                return Err(error);
            }
        }
        let initializer = if is_instance {
            instance.type_lookup(class, "__init__")
        } else {
            None
        };
        match initializer {
            Some(initializer) => {
                let mut init_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len() + 1);
                // SAFETY: initializer 由类型字典持有；created 是新引用；实参仍归本函数。
                unsafe {
                    instance.incref_object(initializer.as_ptr());
                    instance.incref_object(created.as_ptr());
                }
                init_args.push(created);
                // 原实参与关键字实参转交给 `__init__`
                init_args.extend(args.iter().copied());
                // **`__init__` 抛错 ⇒ 本函数持有的 `created` 要还**（`init_args`／`kwargs`
                // 已转移给 `call_callable`，由它按约归还 ✓；`created` 是构造函数交出的新引用，
                // 先前 `?` 上抛时漏还 ⇒ 每失败一次漏一个实例）。
                // **A-4 P2**：外层 CALL 直接命中本类时，`__init__` 的脚本帧交给驱动
                // （`call_initializer` 内部置完成模式并校验返回值必须为 `None`）。
                if let Err(error) = call_initializer(
                    instance,
                    class,
                    created,
                    initializer,
                    init_args,
                    kwargs,
                    opcode,
                ) {
                    release(instance, created);
                    return Err(error);
                }
                // 形参所有权（round 98 起默认）：帧已归还实参 ⇒ 不再补这一份（`PYAWA_FRAME_OWN=0` 才补）。
                if !crate::instance::frame_own_params() {
                    let own_finalizer = instance
                        .type_lookup_owner(class, "__del__")
                        .is_some_and(|(owner, _)| owner == class);
                    if instance.type_name(instance.type_of(initializer)) == "function"
                        && !own_finalizer
                    {
                        release(instance, created);
                    }
                }
            }
            None => {
                // 没有 `__init__`：把调用方那份实参归还
                for argument in args.iter().copied() {
                    release(instance, argument);
                }
                for (key, value) in kwargs.iter().copied() {
                    release(instance, key);
                    release(instance, value);
                }
            }
        }
        return Ok(created);
    } else {
        // 没有覆写 ⇒ 上面槽已给出实例 ✓
        created_from_slot.expect("槽路径已给出实例")
    };

    // **抽象类拦截**（round 64）：参照在 `object.__new__` 里就报 ✓。
    if let Err(error) = reject_abstract_instantiation(instance, class, &class_name) {
        release(instance, created);
        for argument in args.iter().copied() {
            release(instance, argument);
        }
        for (key, value) in kwargs.iter().copied() {
            release(instance, key);
            release(instance, value);
        }
        return Err(error);
    }

    // `__init__`（`OM-14`：子类覆写要生效）。找到就"实例在先、实参在后"地调它。
    // **默认的 `object.__init__` 不算"有 `__init__`"**（第 310 轮）：它是本轮才挂上去的
    // （为了"在类型对象上取 dunder" ✓）⇒ 若不排除，`class C: pass` 的 `C(1)` 就会走"调
    // `__init__`"这条路 ⇒ **不再**报 `C() takes no arguments` ✗（`type_call` 那道测试当场变红 ✓）。
    let default_init = instance.hot_type(HotId::Object)
        .and_then(|object| instance.type_lookup(object, "__init__"));
    let initializer = instance
        .type_lookup(class, "__init__")
        .filter(|found| Some(*found) != default_init);
    if let Some(initializer) = initializer {
        let mut call_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len() + 1);
        // SAFETY: initializer 由类型字典持有，存活；这里新增一份引用交给调用。
        unsafe { instance.incref_object(initializer.as_ptr()) };
        // SAFETY: created 是刚拿到的新引用；调用方那份由 `call_callable` 的返回交出，
        // 这里额外加一份给实参表。
        unsafe { instance.incref_object(created.as_ptr()) };
        call_args.push(created);
        call_args.extend(args.iter().copied());
        // **`__init__` 抛错 ⇒ 本函数持有的 `created` 要还**（同覆写支的口径：`call_args`／
        // `kwargs` 已转移给 `call_callable`，它按约归还；`created` 是槽位交出的新引用）。
        // **A-4 P2**：外层 CALL 直接命中本类时，`__init__` 的脚本帧交给驱动；
        // 其余情况照旧嵌套，返回值必须为 `None`（否则参照报 TypeError）。
        if let Err(error) = call_initializer(
            instance,
            class,
            created,
            initializer,
            call_args,
            kwargs,
            opcode,
        ) {
            release(instance, created);
            return Err(error);
        }
        // 形参所有权（round 98 起默认）：帧已归还实参 ⇒ 不再补这一份（`PYAWA_FRAME_OWN=0` 才补）。
        if !crate::instance::frame_own_params() {
            let own_finalizer = instance
                .type_lookup_owner(class, "__del__")
                .is_some_and(|(owner, _)| owner == class);
            let is_function_initializer =
                instance.type_name(instance.type_of(initializer)) == "function";
            if is_function_initializer && !own_finalizer {
                release(instance, created);
            }
        }
        // initializer 的那份引用由 `call_callable` 接手（它内部会按需释放）
    } else {
        // 没有 `__init__`，且走的是**通用分配**（`attribute_new`）时，带实参创建就是错的
        // （实测 `Empty(1)` ⇒ `Empty() takes no arguments`）。
        //
        // 判据必须限定在通用分配上：内建类型（`ValueError('x')` 一类）的 `new` 槽是自己的
        // 实现、本来就能吃实参，不该被这条规则误伤。用**类型标志**而不是比较函数指针
        // （`rustc` 明说函数地址不保证唯一）。
        // SAFETY: class 由注册表持有。
        let generic_allocation = unsafe { class.as_ref() }.has_generic_allocation();
        // **参照的实现规则**（第 229 轮修 ✗）：`X() takes no arguments` 只该在"`__new__` 是
        // `object.__new__`（没被覆盖）+ `__init__` 也没被覆盖"时出现 ✓；**覆盖了 `__new__`** 的
        // 类型（如 `module` ✓ —— 它的 `new` 槽是 `attribute_new` ✓）**允许**多余实参 ✓。
        // 先前一律按"通用分配"报错 ✗ ⇒ `types.ModuleType("x")` 报
        // `TypeError: module() takes no arguments` ✗（`Lib/` 里造模块对象的写法就断在这 ✓）。
        let overrides_new = instance.hot_type(HotId::Module)
            .map(|module_type| module_type.cast::<crate::TypeObject>() == class)
            .unwrap_or(false);
        // **参照语义**（第 247 轮补 ✓）：`module("名字")` 走的是"覆盖了 `__new__`"这条路 ✓
        // ⇒ `object.__init__` 允许并忽略多余实参 ✓，但参照的 `module.__init__` 会**把名字记下** ✓
        //（实测 `types.ModuleType("x").__name__ == "x"` ✓）。这里补上这一步 ✓。
        if overrides_new && !args.is_empty() {
            if let Some(name) = instance.text_of(args[0]).map(|text| text.to_owned()) {
                let value = instance.new_str(&name);
                crate::executor::runtime::discard_exec_result(
                    instance,
                    crate::executor::protocol::instance_attribute_set(
                        instance,
                        created,
                        "__name__",
                        value,
                        0,
                    ),
                );
            }
        }
        let exception_subclass = instance.hot_type(HotId::BaseException)
            .is_some_and(|base| instance.is_subtype(class, base));
        if generic_allocation
            && !overrides_new
            && !exception_subclass
            && (!args.is_empty() || !kwargs.is_empty())
        {
            for argument in args {
                release(instance, argument);
            }
            for (key, value) in kwargs {
                release(instance, key);
                release(instance, value);
            }
            release(instance, created);
            let message = format!("{class_name}() takes no arguments");
            return Err(raise_builtin(instance, "TypeError", &message));
        }
        for argument in args {
            release(instance, argument);
        }
        for (key, value) in kwargs {
            release(instance, key);
            release(instance, value);
        }
    }
    return Ok(created);
}
