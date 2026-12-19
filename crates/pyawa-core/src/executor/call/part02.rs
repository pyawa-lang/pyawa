// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use super::type_call::construct_type_callable;

pub(crate) fn call_callable(
    instance: &Instance,
    callable: NonNull<Header>,
    bound_self: Option<NonNull<Header>>,
    args: Vec<NonNull<Header>>,
    kwargs: Vec<(NonNull<Header>, NonNull<Header>)>,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    // SAFETY: callable 是帧值栈上的存活对象。
    let ty = unsafe { callable.as_ref() }.ty();
    // **W3b**：最高频内建 `len(精确容器)` 的直取快路（不碰通用协议/参数绑定）。
    if args.len() == 1
        && kwargs.is_empty()
        && bound_self.is_none()
        && ty == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_fn 已登记")
    {
        // SAFETY: 类型刚确认。
        let builtin = unsafe { &*callable.as_ptr().cast::<crate::BuiltinFunctionObject>() };
        if builtin.name() == "len" {
            let argument = args[0];
            let argument_type = instance.type_of(argument);
            let exact = [
                HotId::List, HotId::Tuple, HotId::Dict, HotId::Str,
                HotId::Bytes, HotId::ByteArray, HotId::Range,
            ]
            .into_iter()
            .any(|id| instance.hot_type_is(id, argument_type));
            if exact {
                if let Some(length) = instance.length_of(argument) {
                    let result = instance.new_int(length as i64);
                    for argument in args {
                        // SAFETY: 实参由本次调用交出。
                        unsafe { instance.release_object(argument.as_ptr()) };
                    }
                    for (key, value) in kwargs {
                        unsafe {
                            instance.release_object(key.as_ptr());
                            instance.release_object(value.as_ptr());
                        }
                    }
                    return Ok(result);
                }
            }
        }
    }
    // 本层接线的可调用：函数、**类型对象**（`OM-11` 的 `new` 槽）与**绑定方法**。
    // 内建可调用对象（`builtin_function_or_method`）随后补。
    // `OM-11` 的 `call` 槽：类型自带调用语义（宿主函数一类走这条）
    // SAFETY: callable 是存活对象。
    // **类调用（`C(...)`）与元类型自身调用（`type(x)`）要分开** ✓（第 183 轮实证 ✓）：
    // `C` 的**类型**是元类型 ✓ ⇒ 若照抄元类型的 call 槽 ✗，`C(...)` 会被**劫走** ✗
    //（实测：13 条语料当场红 ✗，`TypeError: cannot create 'type' instances` ✓）。
    // 所以：**只有元类型自己**（self-typed ✓）被调用时才走 call 槽 ✓；其余**一切类**一律走**实例化** ✓。
    let callable_is_metatype = instance.is_type_object(callable)
        && unsafe { callable.as_ref() }.ty().as_ptr() == callable.as_ptr().cast::<TypeObject>();
    let call_slot = if instance.is_type_object(callable) && !callable_is_metatype {
        None
    } else {
        unsafe { ty.as_ref() }.slots().call
    };
    // **A-4 P4b-2**：容器 repr/str 的 CALL 期间"允许 worklist 挂起"守卫（任何返回都会清位）。
    let mut _repr_arm: Option<ReprArmGuard<'_>> = None;
    // **A-4 P4**：`repr(obj)` 的用户脚本 `__repr__` ⇒ 挂起（仅外层字节码 CALL 直命中 repr）。
    if !callable_is_metatype
        && unsafe { callable.as_ref() }.ty()
            == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_fn 已登记")
        && args.len() == 1
        && kwargs.is_empty()
        && outer_call_authorized(instance, callable)
    {
        // SAFETY: 类型身份刚确认 ⇒ `BuiltinFunctionObject` 载荷。
        let builtin = unsafe { &*callable.as_ptr().cast::<crate::builtin_objects::BuiltinFunctionObject>() };
        if builtin.name() == "repr" {
            if let Some((dunder, this, dunder_name)) =
                text_dunder(instance, args[0], "__repr__")
            {
                return suspend_text_call(
                    instance, dunder, this, dunder_name, "__repr__", args, kwargs, opcode,
                );
            }
            // **A-4 P4b-2**：参数是内建容器（A-1 worklist 路径）⇒ 允许 worklist 在元素脚本
            // dunder 处挂起；真正挂起由 `container_repr` 消费这个置位。
            if crate::builtin_objects::repr_worklist::inline_kind(instance, args[0]).is_some() {
                if let Some(caller) = instance.current_frame() {
                    // SAFETY: caller 是正在执行本次调用的帧，存活。
                    let frame = unsafe { &*caller.as_ptr().cast::<Frame>() };
                    frame.set_native_plan_armed(true);
                    _repr_arm = Some(ReprArmGuard { frame });
                }
            }
        }
    }
    if let Some(slot) = call_slot {
        // SAFETY: 槽位契约见 `CallFn`（借用视图 ＋ 新引用返回值）。
        let result = unsafe { slot(callable.as_ptr(), bound_self, &args, &kwargs, instance) };
        for argument in args {
            release(instance, argument);
        }
        for (key, value) in kwargs {
            release(instance, key);
            release(instance, value);
        }
        return result;
    }

    let callable_type_ok = ty == instance.hot_type(HotId::Function).expect("function 已登记")
        || instance.is_type_object(callable)
        || ty == instance.hot_type(HotId::Method).expect("method 已登记")
        || ty == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记");
    // **`__call__`**（第 593 轮真缺口 ✓）：参照的调用协议里，**实例**只要有 `__call__` 就可调用 ✓
    // （先前 core 里**一处都没有** ✗ ⇒ 任何带 `__call__` 的用户类都报
    // `TypeError: 'X' object is not callable` ✗；`_sre.template` 要返回的**模板可调用对象**也压在这上面 ✓）。
    // 走**同一条属性通道** ✓（`attribute_lookup` ✓，与 `TS-44` 的其它方法一致 ✓）；`this` 就是 self ✓。
    if !callable_type_ok {
        if let Some(found) = attribute_lookup_swallowing(instance, callable, "__call__") {
            let (function, this) = match found {
                Attribute::Method { function, this } => (function, this),
                Attribute::Value(method) | Attribute::Owned(method) => (method, callable),
            };
            // **`self_or_null` 那一格就是位置实参** ✓（第 625 轮真 bug 修 ✗）：装饰器应用编译成
            // `[装饰器, 被装饰对象] CALL 0` ✓（参照 `dis` 实测 ✓）⇒ 被装饰对象落在 `self_or_null` 槽 ✓，
            // 对"**非绑定**可调用"它就是**第一个位置实参** ✓。先前这一格在这条路上被**整格丢掉** ✗ ⇒
            // `@obj`（`obj` 带 `__call__`）报 `__call__() missing 1 required positional argument` ✓；
            // `functools.wraps` 返回的 `partial` 正是这么被套到 `reduce` 上的 ✓（实测它进 `__call__`
            // 时 `args＝()` ✗）。
            let mut call_args = args;
            if let Some(forwarded) = bound_self {
                // **借用要变成实参表那份**（`P3-41` round 43 修 ✗）：`call_args` 是**转移**语义 ⇒
                // 直接塞借用指针会让被调方释放掉调用方那份 ⇒ 双重释放（实测 `import unittest` 崩：
                // `malloc(): unaligned tcache chunk detected`）。先 incref，调用方之后再还自己那份 ✓。
                // SAFETY: forwarded 由调用方保证存活。
                unsafe { instance.incref_object(forwarded.as_ptr()) };
                call_args.insert(0, forwarded);
            }
            // **A-4 P2**：外层字节码 CALL 的目标就是这个可调用实例 ⇒ 内层 `__call__` 的脚本帧
            // 交给驱动；返回值就是 CALL 的结果（`CallCompletion::Result`）。
            let _completion = if outer_call_authorized(instance, callable) {
                CallCompletionGuard::install(instance, FrameCallCompletion::Result)
            } else {
                None
            };
            return call_callable(instance, function, Some(this), call_args, kwargs, opcode);
        }
        // **`tp_call` 沿 MRO 继承** ✓（task-7）：上面只查了**精确类型**的 `call` 槽 ✗ ——
        // 参照的 `tp_call` 在**建子类时从基类继承** ✓（`class KeyedRef(weakref.ref)` 的实例照旧
        // 可调用 ✓）。动因：`Lib/importlib/_bootstrap.py` 的 `_WeakValueDictionary` 把嵌套
        // `KeyedRef` 放进 `data` 并在 `data[key]()` 里调用 ✓ —— 先前报
        // `TypeError: 'KeyedRef' object is not callable` ✗ ⇒ `importlib.import_module` 进
        // `_ModuleLock`（第二跳）就崩 ✗。
        // **只在"实例调用"这条路上找** ✓：类对象（含元类实例）走下面的实例化分派 ✓，
        // 且它们已在上面 `callable_type_ok` 判为 true ⇒ 到不了这里 ✓。
        // **`__call__` 优先** ✓：上面那条属性通道已先试过（`__call__` 在参照里就是"在更近的类上
        // 定义 tp_call 槽"的同义物 ✓），到这里说明整条 MRO 都没有 `__call__` ✓ ⇒ 才退到原生槽 ✓。
        if let Some(slot) = inherited_call_slot(ty) {
            // SAFETY: 槽位契约见 `CallFn`（借用视图 ＋ 新引用返回值）；`callable` 仍是原对象 ✓。
            let result = unsafe { slot(callable.as_ptr(), bound_self, &args, &kwargs, instance) };
            for argument in args {
                release(instance, argument);
            }
            for (key, value) in kwargs {
                release(instance, key);
                release(instance, value);
            }
            return result;
        }
    }
    if !callable_type_ok {
        for value in args {
            release(instance, value);
        }
        for (key, value) in kwargs {
            release(instance, key);
            release(instance, value);
        }
        // 实测：不可调用的对象被调用 ⇒ `TypeError: '<类型名>' object is not callable`
        // （此前报的是 VM 级的 `Unsupported`，属"没有实测口径就当没实现"；现在照参照报）
        // SAFETY: callable 是存活对象。
        let name = instance.type_name(unsafe { callable.as_ref() }.ty());
        return Err(raise_builtin(
            instance,
            "TypeError",
            &format!("'{name}' object is not callable"),
        ));
    }

    // **类型对象被调用**（`list()`／`ValueError("x")`）：走类型自己的 `new` 槽（`OM-11`／`OM-14`），
    // 然后按 `OM-14` 找 `__init__`（Python 子类的覆写就落在那里）。
    // SAFETY: callable 是存活对象。
    // **`is_type_object` 才是对的判据** ✓（第 269 轮真 bug ✗）：先前要求"元类型**恰好是** `type`" ✗
    // ⇒ 元类型是 **Python 类**（`ABCMeta` 一族 ✓）的类被当成**不可调用** ✗（实测 `Lib/os.py` 的
    // `_Environ(...)` ⇒ `TypeError: 'ABCMeta' object is not callable` ✗）。一切**类对象**都该走实例化 ✓。
    if instance.is_type_object(callable) {
        return construct_type_callable(instance, callable, bound_self, args, kwargs, opcode);
    }

    // **先剥绑定方法**：剥出来的可能是函数（下面按"绑定位置参数"调），也可能是**原生**
    // （走原生分支、self 当 `bound` 递进去）。顺序很要紧——原生的
    // `BuiltinFunctionObject` 与 `FunctionObject` 布局不同，先当函数读会读到错位的内存
    // （症状是"misaligned pointer dereference"）。
    //
    // **可以嵌套多层**（task-18 实测 ✗）：`classmethod(A().foo)` 的 `__func__` 本身就是一个
    // **绑定方法**（`MethodObject` 里再套 `MethodObject`）；`B.bar()` 在参照里等价
    // `A().foo(B)` ✓。先前只剥**一层** ✗ ⇒ 剩下的仍是 `method` 对象却按 `FunctionObject`
    // 读载荷 ✗ ⇒ `function_defaults` 的 `to_vec` 读到垃圾长度 ⇒ `capacity overflow`／
    // misaligned panic（官方 `test_decorators` 的 `test_bound_function_inside_classmethod` ✓）。
    //
    // 剥法照参照的 `MethodType(f, x)(*a) == f(x, *a)` ✓：**每层方法对象的 `this`** 都是
    // "下一层的第一个位置实参"，**最内层**的 `this` 才是真正的绑定 self ✓。
    // **调用方交来的 `bound_self` 在 callable 是方法对象时按旧口径丢弃** ✓ —— 那是内部调用点
    // （`iter_value` 的 `__iter__`、`call_dunder_method` 一族）给"**未绑定**函数"准备的 self；
    // 方法对象自带 `this` ✓，再塞一份会把 receiver 重复传进去 ✗（实测 `range` 迭代当场
    // `TypeError: range indices must be integers or slices, not range` ✗）。
    // SAFETY: callable 是存活对象。
    let method_type = instance.hot_type(HotId::Method).expect("method 已登记");
    let caller_bound_self = bound_self;
    let mut callable = callable;
    let mut args = args;
    let mut layer_self: Option<NonNull<Header>> = None;
    while unsafe { callable.as_ref() }.ty() == method_type {
        // SAFETY: 类型身份刚确认 ⇒ 载荷是 `MethodObject`；函数与实例都由它持有、存活
        //（方法对象各持一份引用 ⇒ 整条链在调用期间都活着 ✓）。
        let method = unsafe { &*callable.as_ptr().cast::<MethodObject>() };
        let inner = method.function();
        let this = method.this();
        if let Some(previous_layer) = layer_self {
            // 上一层方法对象的 `this` ⇒ 本层调用的**第一个位置实参** ✓（上面那条 `MethodType` 等式）。
            // 实参表按"转移语义"被下面的调用路径消费 ⇒ 这里先新增一份 ✓。
            // SAFETY: previous_layer 由上一层方法对象持有、存活。
            unsafe { instance.incref_object(previous_layer.as_ptr()) };
            args.insert(0, previous_layer);
        }
        layer_self = Some(this);
        callable = inner;
    }
    // 单层方法 ⇒ 最内层 `this` 就是它自己的绑定 self（与旧口径一致 ✓）；没有方法层 ⇒ 用调用方的。
    let bound_self = match layer_self {
        Some(innermost) => Some(innermost),
        None => caller_bound_self,
    };

    // **原生可调用对象**（`AB-24`：宿主函数与内建函数的落点）：实参以**借用视图**递进去，
    // 返回值是**新引用**。绑定方法形态在这里剥掉绑定并当第一个位置实参。
    // SAFETY: callable 是存活对象。
    if unsafe { callable.as_ref() }.ty() == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记") {
        // SAFETY: 类型身份已确认。
        let native = unsafe { &*callable.as_ptr().cast::<BuiltinFunctionObject>() };
        let function = native.function();
        // **未绑定方法描述符**（round 151）：从**类型对象**上取内建方法（`list.__len__`）时，
        // 名字带 `descriptor:` 前缀 ⇒ 把**第一个位置实参**当 `self` ✓（参照的 method_descriptor ✓）。
        // 用名字前缀而不是加结构字段：`BuiltinFunctionObject::new` 由 `py_object!` 按字段生成，
        // 加字段要改 20+ 个调用点且动布局尺寸 ✓ —— 前缀是零成本约定（名字只在 repr 用 ✓）。
        let descriptor = native.name().starts_with("descriptor:");
        let (bound, forwarded) = if descriptor && bound_self.is_none() && !args.is_empty() {
            (Some(args[0]), &args[1..])
        } else {
            let bound = match bound_self {
                Some(self_object) => Some(self_object),
                None => None,
            };
            (bound, &args[..])
        };
        // SAFETY: 签名契约见 `NativeFn`（借用视图 ＋ 新引用返回值）。
        let result = unsafe { function(instance, bound, forwarded, &kwargs) };
        // 借用视图：实参的引用仍归本函数，调用完要按约归还
        for argument in args {
            release(instance, argument);
        }
        for (key, value) in kwargs {
            release(instance, key);
            release(instance, value);
        }
        // `bound` 是**借用**：不在这里释放（调用方持有；契约见本函数开头）
        return result;
    }

    // **W6-2**：直接借用函数载荷的 defaults/kwdefaults，不再每次 clone 一个 Vec。
    // SAFETY: 上面的类型分派已确认进入函数路径，callable 存活到本次调用结束。
    let function_object = unsafe { &*callable.as_ptr().cast::<FunctionObject>() };
    let code_header = function_object.code();
    let defaults = function_object.defaults();
    let kwdefaults = function_object.kwdefaults();
    // **`__globals__`**：函数帧的全局映射取自函数自己（`BC-57`）；`MAKE_FUNCTION` 时捕获。
    let function_globals = {
        // SAFETY: callable 是存活对象。
        let is_function = unsafe { callable.as_ref() }.ty() == instance.hot_type(HotId::Function).expect("function 已登记");
        if is_function {
            // SAFETY: 类型身份已确认。
            unsafe { &*callable.as_ptr().cast::<FunctionObject>() }.globals()
        } else {
            None
        }
    };
    // SAFETY: 函数持有一份对 code object 的引用，故它在函数存活期间有效。
    let code = unsafe { &*code_header.as_ptr().cast::<CodeObject>() };

    // **B Phase3**：极简函数／方法体内联（属性读写、全局 `g = g + 1; return g`），不建 Frame。
    if kwargs.is_empty()
        && defaults.is_empty()
        && kwdefaults.is_none()
        && function_object.closure_slice().is_empty()
        && code.flags() & 0x2a0 == 0
    {
        if let Some(result) = try_inline_attr_method(instance, code, bound_self, &args) {
            for argument in args {
                release(instance, argument);
            }
            return result;
        }
        if let Some(result) =
            try_inline_global_add1(instance, code, function_globals, bound_self, &args)
        {
            for argument in args {
                release(instance, argument);
            }
            return result;
        }
    }

    if let Some(self_object) = bound_self {
        // 契约：`bound_self` 是**借用**（调用方持有那份引用）；实参表由 `bind_arguments` 接手，
        // 故这里先为它新增一份。
        // SAFETY: self_object 由调用方保证存活。
        unsafe { instance.incref_object(self_object.as_ptr()) };
        args.insert(0, self_object);
    }

    let mut locals = code.take_frame_locals(code.nlocals());
    // **B Phase3**：精确位置实参、无默认／无 varargs／无 kwargs／无 kwonly ⇒ 直填 locals，跳过 bind 全表。
    let exact_positional = kwargs.is_empty()
        && defaults.is_empty()
        && kwdefaults.is_none()
        && !code.has_varargs()
        && !code.has_varkeywords()
        && code.kwonlyargcount() == 0
        && args.len() == code.argcount()
        && code.nlocals() >= code.argcount();
    if exact_positional {
        for (index, value) in args.into_iter().enumerate() {
            locals[index] = Some(value);
        }
    } else {
        bind_arguments(instance, code, args, kwargs, &defaults, kwdefaults, opcode, &mut locals)?;
    }

    // **帧类型是"内部"类型** ✓（不进探测表 ✓）⇒ 这里必须用 `type_named` ✗（用 `builtin_type` 会 panic ✓）。
    let frame_type = instance.hot_type(HotId::Frame)
        .expect("引导期已登记 frame 类型（内部类型 ✓）");
    let frame = instance.alloc_frame(Frame::for_code_with_locals(
        frame_type,
        &own_code(instance, code_header),
        locals,
    ));
    if let Some(mapping) = function_globals {
        // 帧接手的是**新引用**（`Frame::clear` 会释放它）
        // SAFETY: 映射由函数持有，存活。
        unsafe { instance.incref_object(mapping.as_ptr()) };
        frame.get().set_globals(mapping);
    }

    // **建帧装闭包**（`CPython` 3.11+ 的时机）：第 i 个自由槽 ← 闭包元组第 i 项（cell 对象）
    // **整条闭包一次装完** ✓（第 637 轮真 bug 修 ✗）：先前是**逐条**调 `install_closure(&[cell])` ✗
    // —— 而 `install_closure` 自己会从**第一个** `Free` 槽开始按序装 ✓ ⇒ 每一次调用**都装到槽 0** ✗
    // ⇒ 第二个及之后的自由变量**永远拿到空 cell** ✓（实测 `def c(first, second=2): def inner():
    // return first + second` ⇒ 读 `second` 报 "free variable … 还没有值" ✗；`functools.lru_cache` 的
    // `decorating_function`（闭包 `maxsize`／`typed` ✓）同型 ✓ —— `import re` 就断在这 ✓）。
    let closure = function_object.closure_slice();
    for cell in closure.iter() {
        // SAFETY: cell 由函数的闭包持有，存活；帧要自己那份引用。
        unsafe { instance.incref_object(cell.as_ptr()) };
    }
    // SAFETY: 上面每条各新增一份引用，由 `install_closure` 接手 ✓。
    let _ = frame.get().install_closure(&closure);

    // **生成器／协程函数**（`CO_GENERATOR` ＝ 32、`CO_COROUTINE` ＝ 128，都实测过）：
    // `CALL` **不**跑函数体，而是把挂起的帧包成对应的对象交出去
    // （实测骨架：函数体第一条是 `RETURN_GENERATOR`，恢复时才从 `POP_TOP` 继续）。
    // 两者的载荷同形（一个挂起的帧 ＋ 标志），只是类型不同：`repr` 的词、以及协程**不是迭代器**。
    // **判定顺序**（round 219）：异步生成器（0x200）／协程（0x80）先于普通生成器（0x20）——
    // async 体的合成 `yield` 也会带 `0x20` 吗？规范上不带（参照 flags 0x203／0x83 ✓）；
    // 本层编译器已按 `is_async` 清掉 `0x20`，这里保持"先特例后普通"更稳 ✓。
    let wrapped_type = if code.flags() & 0x200 != 0 {
        Some("async_generator")
    } else if code.flags() & 0x80 != 0 {
        Some("coroutine")
    } else if code.flags() & 0x20 != 0 {
        Some("generator")
    } else {
        None
    };
    if let Some(type_name) = wrapped_type {
        frame.get().suspend()?;
        // 生成器要**自己持有一份帧的引用**（`GeneratorObject` 的 traverse／clear 会释放它）——
        // 漏了这一份，`call_callable` 一返回帧就被释放，生成器拿到的是悬垂指针。
        // SAFETY: frame 由本函数持有，这里新增一份引用交给生成器。
        unsafe { instance.incref_object(frame.as_ptr().cast::<Header>().as_ptr()) };
        let generator = instance.alloc(GeneratorObject::new(
            builtin_type(instance, type_name),
            frame.as_ptr().cast::<Header>(),
            Cell::new(false),
            Cell::new(false),
            Cell::new(false),
        ));
        let generator_header = generator.as_ptr().cast::<Header>();
        // **`f_generator` 反向引用**（round 83／round 315）：**借用**，不新增引用。
        // 生成器→帧是强引用；帧→生成器若也强引用就成环，生成器被丢弃后帧/局部变量
        // 要等 GC 才清（refcount 探针 +1）。`generator_clear` 会在释放帧前清这里。
        frame.get().set_generator_borrowed(Some(generator_header));
        return Ok(generator.into_raw().cast::<Header>());
    }

    // **调用深度记账**（第 319 轮）：本层的"调用"就是这里的 **Rust 递归** ✗ ⇒ 不设限的话
    // Python 层的深递归会顶穿**原生栈**（对拍测试线程的栈更小 ⇒ 那族 `-11` × 29 就是这么来的 ✓）。
    // 记账点选在**真正要跑函数体**之前 ✓（生成器那条**不算深度**：它只是把挂起的帧交出去 ✓）；
    // 出错路径与正常路径都要配对 `leave_call` ✓。
    if instance.enter_call().is_err() {
        return Err(instance.raise_builtin_error(
            "RecursionError",
            "maximum recursion depth exceeded",
        ));
    }
    // **S2（P0 起按帧）＋ A-4 P0 挂起内核**：只有**当前正在执行的帧**才是授权来源。
    //
    // 顺序很重要：先看挂起内核（opcode 需要这一次用户调用），再看字节码 CALL 的延迟目标
    // （S2 让 CALL 指令整体完成）。两者都由驱动 `execute_stack` 消费，且都**不新开原生 execute**。
    if let Some(caller_header) = instance.current_frame() {
        // SAFETY: `current_frame` 是正在执行本调用的帧（本调用发生在它的指令内），帧存活；
        // 帧类型由 CurrentFrameGuard 的安装点保证。
        let caller = unsafe { &*caller_header.as_ptr().cast::<Frame>() };
        if caller.suspension_armed() {
            if let Some(value) = caller.suspension_memo_hit(instance) {
                // 重放：这个脚本调用上次已经跑过 ⇒ 直接用上次的结果（不再执行）。
                instance.leave_call();
                // `frame` 由本函数拥有；return 时归还它那份引用（等价于"没跑函数体"）。
                return Ok(value);
            }
            // 第一次遇到本次用户调用 ⇒ 把准备好的帧交回驱动；父帧操作数仍在值栈上。
            caller.arm_suspension(false);
            let raw = frame.as_ptr().cast::<Header>();
            core::mem::forget(frame);
            return Err(ExecError::SuspendScriptCall { frame: raw });
        }
        // **A-4 P2**：`CALL` 的"内层脚本调用"完成模式（类实例化 `__init__`／实例 `__call__`）。
        // 只由本文件在**内层调用之前**一次性置位；消费后子帧返回值按模式完成 CALL。
        if let Some(mode) = caller.take_call_completion() {
            let mut result_override = None;
            let mut next_default = None;
            let mut text_label = None;
            let mut native_child = false;
            match mode {
                FrameCallCompletion::Result => {}
                FrameCallCompletion::Override(value) => result_override = Some(value),
                FrameCallCompletion::NextDefault(value) => next_default = Some(value),
                FrameCallCompletion::Text(label) => text_label = Some(label),
                FrameCallCompletion::NativeChild => native_child = true,
            }
            instance.set_pending_function(Some(callable));
            let raw = frame.as_ptr().cast::<Header>();
            // **转移**这份帧引用给驱动（`Owned` 的 Drop 会释放；这里刻意不让它跑）。
            core::mem::forget(frame);
            return Err(ExecError::DeferredScriptCall {
                frame: raw,
                result_override,
                next_default,
                text_label,
                native_child,
            });
        }
        if caller.deferred_target() == Some(callable) {
            caller.set_deferred_target(None);
            instance.set_pending_function(Some(callable));
            let raw = frame.as_ptr().cast::<Header>();
            // **转移**这份帧引用给驱动（`Owned` 的 Drop 会释放；这里刻意不让它跑）。
            core::mem::forget(frame);
            return Err(ExecError::DeferredScriptCall {
                frame: raw,
                result_override: None,
                next_default: None,
                text_label: None,
                native_child: false,
            });
        }
    }
    static FRAME_DROP_DEBUG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let frame_debug = crate::diag::flag_cached("PYAWA_FRAME_DROP_DEBUG", &FRAME_DROP_DEBUG);
    if frame_debug {
        // SAFETY: frame 刚分配，存活；code 名用于过滤。
        let name = unsafe { &*code_header.as_ptr().cast::<crate::CodeObject>() }
            .name()
            .to_owned();
        eprintln!(
            "[frame-drop] begin code={name} ptr={:p} rc={}",
            frame.as_ptr(),
            frame.get().header.refcount()
        );
    }
    // JIT 自调用 ABI：当前函数对象在函数体执行期间可见；保留一份引用防被调用者提前释放。
    let previous_function = instance.current_function();
    let held_function = instance.retain(callable);
    instance.set_current_function(Some(held_function));
    let self_runner = instance.take_jit_self_runner();
    let outcome = if let Some(runner) = self_runner {
        match execute_with_jit_runner(instance, &frame, runner) {
            Ok(Some(value)) => Ok(ExecOutcome::Returned(value)),
            Ok(None) => execute(instance, &frame),
            Err(error) => Err(error),
        }
    } else {
        execute(instance, &frame)
    };
    instance.set_current_function(previous_function);
    // SAFETY: held_function 是本次 retain 的引用；当前帧已返回。
    unsafe { instance.release_object(held_function.as_ptr()) };
    instance.leave_call();
    if frame_debug {
        // SAFETY: frame 仍由本函数持有。
        let name = unsafe { &*code_header.as_ptr().cast::<crate::CodeObject>() }
            .name()
            .to_owned();
        eprintln!(
            "[frame-drop] end code={name} ptr={:p} rc={}",
            frame.as_ptr(),
            frame.get().header.refcount()
        );
    }
    let frame_rc_before_return = frame.get().header.refcount();
    let result = match outcome {
        Ok(ExecOutcome::Returned(value)) => Ok(value_into_raw(instance, value)),
        Ok(ExecOutcome::Yielded(_)) => Err(ExecError::Unsupported {
            opcode,
            what: "非生成器函数不该让出（码元被改坏了？）",
        }),
        Err(ExecError::Raised { exception }) => {
            // **逐帧展开回溯链**（round 84）：参照里异常穿过**每一个 Python 帧**都会往
            // `__traceback__` 链上补一条（`tb_frame` = 该帧、`tb_next` = 内层那条）✓；
            // 先前只有 `raise()` 在抛出帧挂一条 ✗ ⇒ `tb_next` 只剩 1 帧 ✗（`test_frame` 的
            // `make_frames` 沿 tb_next 走不到 outer/inner ⇒ 多格红 ✓）。
            // 时机：`execute` 返回时 `CurrentFrameGuard` 已把 `current_frame` 还原成**调用者**
            // ⇒ 这条 tb 的 `tb_frame` 正是调用者、行号停在 CALL 位置 ✓。
            crate::executor::runtime::attach_traceback(instance, exception.get());
            Err(ExecError::Raised { exception })
        }
        Err(other) => Err(other),
    };
    if frame_debug {
        // SAFETY: frame 仍由本函数持有（即将 drop）。
        eprintln!(
            "[frame-drop] before-drop ptr={:p} rc={frame_rc_before_return}",
            frame.as_ptr()
        );
    }
    // **显式落域**（round 196 诊断）：正常作用域结束也该落域；显式 `drop` 便于确认。
    drop(frame);
    result
}
