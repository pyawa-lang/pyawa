// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 取生成器/协程的目标帧（用于按协程取消 host await）。
pub(crate) fn generator_frame(instance: &Instance, object: NonNull<Header>) -> Option<NonNull<Header>> {
    let name = instance.type_name(instance.type_of(object));
    if name != "generator" && name != "coroutine" {
        return None;
    }
    // SAFETY: 类型身份已确认。
    Some(unsafe { (&*object.as_ptr().cast::<pyawa_core::GeneratorObject>()).frame() })
}

pub(crate) unsafe fn resume_inner(
    state: *mut pa_state,
    nargs: i32,
    nresults: i32,
    throw: bool,
) -> i32 {
    let state = state_or!(state);
    if nresults != 1 || nargs < 0 || (throw && nargs != 1) || (!throw && nargs > 1) {
        return status::PA_ERR_INVALID;
    }
    let nargs = nargs as usize;
    if state.stack.len() < nargs + 1 {
        return status::PA_ERR_INVALID;
    }
    let target = match state.stack.get(-((nargs + 1) as i32)) {
        Some(slot) => slot.object,
        None => return status::PA_ERR_INVALID,
    };
    if generator_finished(&state.instance, target) {
        return status::PA_ERR_INVALID;
    }
    if !throw && nargs == 1 && !generator_started(&state.instance, target) {
        return status::PA_ERR_INVALID;
    }
    // 在调用/出栈前捕获目标帧：`drain_stack` 可能释放协程的最后一份引用，
    // 之后再解引用 `target` 就是 use-after-free（评审修复）。
    let target_frame = generator_frame(&state.instance, target);
    let method_name = if throw { "throw" } else { "send" };
    let method = match pyawa_core::attribute_read(&state.instance, target, method_name) {
        Ok(value) => value,
        Err(_) => return status::PA_ERR_INVALID,
    };
    // 参数：send(None) 或 send(值)；throw 必须带异常对象。
    let mut args: Vec<NonNull<Header>> = Vec::with_capacity(1);
    if nargs == 0 {
        args.push(state.instance.singletons().none());
    } else {
        match state.stack.get(-1) {
            Some(slot) => args.push(slot.object),
            None => {
                // SAFETY: method 是 attribute_read 交回的新引用。
                unsafe { state.instance.release_object(method.as_ptr()) };
                return status::PA_ERR_INVALID;
            }
        }
    }
    let outcome = pyawa_core::call_value(&state.instance, method, &args, &[]);
    // SAFETY: method 由 attribute_read 新引用，call_value 只借用。
    unsafe { state.instance.release_object(method.as_ptr()) };
    // 无论成败，先收掉"协程 + 实参"这段栈。
    let keep = state.stack.len() - nargs - 1;
    drain_stack(state, keep);
    match outcome {
        Ok(result) => {
            state.stack.push_owned(result);
            status::PA_YIELDED
        }
        Err(pyawa_core::ExecError::Raised { exception }) => {
            let exception_type = state.instance.type_of(exception.get());
            let stop = state.instance.type_named("StopIteration");
            if let Some(stop) = stop {
                if state.instance.is_subtype(exception_type, stop) {
                    let value = pyawa_core::attribute_read(&state.instance, exception.get(), "value");
                    let value = match value {
                        Ok(value) => value,
                        Err(_) => state.instance.retain(state.instance.singletons().none()),
                    };
                    state.stack.push_owned(value);
                    return status::PA_COMPLETED;
                }
            }
            if throw {
                if let Some(frame) = target_frame {
                    state.instance.cancel_host_await_for_frame(frame, 2); // THROW
                }
            }
            let message = exception_message(&state.instance, exception.get());
            state.message = std::ffi::CString::new(message).ok();
            status::PA_ERR_RUNTIME
        }
        Err(pyawa_core::ExecError::Interrupted) => {
            if let Some(frame) = target_frame {
                state.instance.cancel_host_await_for_frame(frame, 0); // INTERRUPT
            }
            status::PA_ERR_INTERRUPT
        }
        Err(_) => status::PA_ERR_RUNTIME,
    }
}

/// `pa_call`／`pa_pcall` 的公共实现（`catch_unwind` 由两个入口各自加，`CX-11`）。
pub(crate) unsafe fn call_inner(
    state: *mut pa_state,
    nargs: i32,
    nresults: i32,
    _protected: bool,
) -> i32 {
    let state = state_or!(state);
    if nargs < 0 || nresults < 0 {
        return status::PA_ERR_INVALID;
    }
    let wanted_results = nresults as usize;
    let nargs = nargs as usize;
    if state.stack.len() < nargs + 1 {
        return status::PA_ERR_INVALID;
    }
    // 收集实参（借用视图：先把槽位取出来，调用时 core 会各自 incref）
    let mut args: Vec<NonNull<Header>> = Vec::with_capacity(nargs);
    for offset in 0..nargs {
        let index = -((nargs - offset) as i32);
        match state.stack.get(index) {
            Some(slot) => args.push(slot.object),
            None => return status::PA_ERR_INVALID,
        }
    }
    let callable = match state.stack.get(-((nargs + 1) as i32)) {
        Some(slot) => slot.object,
        None => return status::PA_ERR_INVALID,
    };
    let outcome = pyawa_core::call_value(&state.instance, callable, &args, &[]);
    // 无论成败，先把"可调用 ＋ 实参"这段栈收掉（归还持有的引用）
    let keep = state.stack.len() - nargs - 1;
    drain_stack(state, keep);
    match outcome {
        Ok(result) => {
            // **`AB-72`**：`nresults` 是**精确**结果数——不足补 `None`、超出截断。
            // v1 的调用固定产出 **1** 个结果（多值通道未来才可能产出更多）。
            if wanted_results == 0 {
                // 丢弃结果（栈已收干净；结果那份引用由这里还）。
                // SAFETY: result 是 `call_value` 交回的新引用，尚未进栈。
                unsafe { state.instance.release_object(result.as_ptr()) };
                return status::PA_OK;
            }
            state.stack.push_owned(result);
            let none = state.instance.singletons().none();
            for _ in 1..wanted_results {
                let padding = state.instance.retain(none);
                state.stack.push_owned(padding);
            }
            status::PA_OK
        }
        Err(pyawa_core::ExecError::Raised { exception }) => {
            // 异常不跨边界逃逸（AB-21）：转成状态码 ＋ 可由宿主取回的信息
            let message = exception_message(&state.instance, exception.get());
            state.message = std::ffi::CString::new(message).ok();
            status::PA_ERR_RUNTIME
        }
        Err(pyawa_core::ExecError::Interrupted) => status::PA_ERR_INTERRUPT,
        Err(_) => status::PA_ERR_RUNTIME,
    }
}

/// 取异常实例的类型名 ＋ 消息（供 `pa_errmsg` 用）。
///
/// 参照未捕获报错的尾行是 `str(exception)` 的口径（`KeyError: 'missing'` 的 repr 层也在里面）⇒
/// **一处真相**在 core 的 `executor::exception_uncaught_text`（形态核与 `str` 槽复用都在那边）。
pub(crate) fn exception_message(instance: &Instance, exception: NonNull<Header>) -> String {
    pyawa_core::executor::exception_uncaught_text(instance, exception)
}

/// `pa_error(st, msg)`：宿主主动抛错（信息写进状态，由 `pa_errmsg` 取回）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针；`msg` 是 NUL 结尾的 UTF-8（可为 `NULL`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_error(state: *mut pa_state, msg: *const c_char) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        // SAFETY: 调用方保证 msg 是 NUL 结尾或 NULL。
        let text = unsafe { host::read_c_string(msg, 4096) }
            .unwrap_or_else(|| "宿主主动抛错".to_owned());
        state.message = std::ffi::CString::new(text).ok();
        status::PA_ERR_RUNTIME
    })
}

/// 按文本比较一个键（键必须是 `str`）。
pub(crate) fn str_equals(instance: &Instance, raw: NonNull<Header>, expected: &str) -> bool {
    // SAFETY: 调用方保证 raw 存活。
    if unsafe { raw.as_ref() }.ty() != instance.singletons().str_type() {
        return false;
    }
    // SAFETY: 类型身份已确认。
    unsafe { &*raw.as_ptr().cast::<StrObject>() }.value() == expected
}

// ---- 宿主函数注册（`AB-24`…`AB-26`）----

/// `pa_register(st, name, fn, sig)`：注入宿主函数（`AB-24`／`AB-25`）。
///
/// 宿主函数**经虚拟栈**收发参数：调用时实参逐个压栈，函数返回后**栈顶**就是它的结果
/// （约定见 [`host`] 模块的文档，`pa.h` 里同样写明）。`sig` **必须**提供（`AB-25`）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针；`name` 是 NUL 结尾的 UTF-8；
/// `function` 是有效的 C 函数；`sig` 按 [`host::pa_sig`] 的契约给出。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_register(
    state: *mut pa_state,
    name: *const c_char,
    function: host::PaHostFn,
    sig: *const host::pa_sig,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        // AB-25：禁止无名签名的宿主函数
        // SAFETY: 调用方按契约给出 sig。
        let Some(signature) = (unsafe { host::read_signature(sig) }) else {
            return status::PA_ERR_INVALID;
        };
        // **`AB-52`／M4**：注册时把 `type_expr` 字符串求值成与 `AB-69` 同形的表示
        // （失败 ⇒ `PA_ERR_INVALID`，不静默降级；前向引用延迟 ⇒ 平台类型）。
        let (typed_params, typed_ret, has_declared_types) = match evaluate_pa_sig_types(
            state,
            &signature,
            Some(state.globals),
        ) {
            Ok(evaluated) => evaluated,
            Err(message) => {
                state.set_message(&message);
                return status::PA_ERR_INVALID;
            }
        };
        // SAFETY: 调用方按契约给出 sig。
        let text_signature = unsafe { host::text_signature(&state.instance, sig) };
        let created = create_host_function(state, &text, function, &signature, text_signature);
        // **来源模块**（task-6／缺口2）：`pa_register` 把宿主函数装进**全局命名空间**
        // ⇒ 参照的 `builtin_function_or_method` 口径是 `"builtins"`（与内建 `len` 同档）。
        state
            .instance
            .set_builtin_function_module(created, "builtins");
        // SAFETY: globals 由本状态持有，存活。
        let mapping = unsafe { &*state.globals.as_ptr().cast::<DictObject>() };
        let position = mapping
            .find_live_position(|key| str_equals(&state.instance, key, &text));
        if let Some(position) = position {
            if let Some((old_key, old_value)) = mapping.remove(position) {
                // SAFETY: 旧键值由字典持有。
                unsafe {
                    state.instance.release_object(old_key.as_ptr());
                    state.instance.release_object(old_value.as_ptr());
                }
            }
        }
        // SAFETY: created 由本状态持有；字典要自己那份。
        unsafe { state.instance.incref_object(created.as_ptr()) };
        let key = state.instance.new_str(&text);
        mapping.insert_raw(key, created);
        if has_declared_types {
            register_pa_sig_typed_signature(
                state,
                function,
                typed_params,
                typed_ret,
                signature.flags,
            );
        }
        status::PA_OK
    })
}

/// 造一个**宿主函数对象**并登账（`pa_register` 与 `AB-67` 的 `pa_module_addfunction` 共用一处 ✓）。
pub(crate) fn create_host_function(
    state: &mut pa_state,
    name: &str,
    function: host::PaHostFn,
    signature: &host::Signature,
    text_signature: Option<String>,
) -> NonNull<Header> {
    // 宿主函数对象的类型（每实例一次）
    let host_type = match state.host_function_type {
        Some(ty) => ty,
        None => {
            let ty = state.instance.new_type(
                "host_function",
                core::mem::size_of::<host::HostFunction>(),
                pyawa_core::Slots::new(host_function_dealloc)
                .with_call(host_function_call)
                .with_getattr(host_function_getattr),
            );
            // **`AB-54`**：给"运行期自描述"两条通用成员（`inspect.signature` 的入口）：
            // - `__call__`：上游 `inspect` 对"非内建函数"的签名分支要求
            //   `getattr_static(type(obj), "__call__")` 非空；这里放一个**委托**到 call 槽的
            //   原生方法（也让 `fn.__call__(...)` 与 CPython 一致可用）；
            // - `__text_signature__` 默认 `None`（与 CPython 里"无文本签名的内建函数"同形；
            //   有注册签名时由**对象级旁表**在属性查找里优先投影出字符串）。
            let call_method = state
                .instance
                .alloc(pyawa_core::BuiltinFunctionObject::new(
                    state
                        .instance
                        .type_named("builtin_function_or_method")
                        .expect("引导期已登记"),
                    "__call__",
                    core::cell::Cell::new(host_function_call_method),
                ))
                .into_raw()
                .cast::<Header>();
            state.instance.set_type_attribute(ty, "__call__", call_method);
            // **`__get__`**：宿主函数在类属性里按普通函数绑定；同时让上游 `inspect` 的
            // `ismethoddescriptor(obj)` 成立（它的 `_signature_is_builtin` 对"方法描述符"走
            // `__text_signature__` 分支——本层没有 `getattr_static` 的完整面，这是可靠入口）。
            let descriptor_get = state
                .instance
                .alloc(pyawa_core::BuiltinFunctionObject::new(
                    state
                        .instance
                        .type_named("builtin_function_or_method")
                        .expect("引导期已登记"),
                    "__get__",
                    core::cell::Cell::new(host_function_descriptor_get),
                ))
                .into_raw()
                .cast::<Header>();
            state.instance.set_type_attribute(ty, "__get__", descriptor_get);
            let none = state.instance.retain(state.instance.singletons().none());
            state.instance.set_type_attribute(ty, "__text_signature__", none);
            state.host_function_type = Some(ty);
            ty
        }
    };
    let object = host::HostFunction::new(
        host_type,
        function,
        state as *mut pa_state,
        name.to_owned(),
        signature.ret_expr.clone(),
        signature.params.clone(),
        signature.flags,
    );
    let created = state.instance.alloc_payload(object).cast::<Header>();
    // **`AB-54`**：文本签名是注册信息的**投影**（给运行期 `inspect.signature` 读；与 `.pyi`
    // 无关）。渲染不出诚实文本时 `None` ⇒ 不设，`__text_signature__` 如实是 `None`。
    if let Some(text) = text_signature {
        state.instance.set_text_signature(created, text);
    }
    // 记下来（持有），脚本里按名字就能拿到
    state.host_functions.push(created);
    // `AB-69`：签名必须在**注册后、任何执行前**声明 ⇒ 记下注册时的执行序号。
    state
        .host_function_serials
        .push((function, state.exec_serial));
    // `AB-53`／`AB-54`：注册账本（`.pyi` 导出与运行期读同一份）
    state.registrations.push(export::Registration {
        name: name.to_owned(),
        is_type: false,
        signature: signature.clone(),
        is_final: false,
        has_instance_dict: false,
    });
    created
}

/// 宿主函数对象的 `dealloc`（`OM-11` 的必填槽）。
///
/// # Safety
///
/// 由 `Instance` 在计数归零后调用（`OM-20` ③）。
pub(crate) unsafe fn host_function_dealloc(ptr: *mut Header) {
    // SAFETY: 调用方保证 ptr 是本类型的一个对象，且计数已归零、clear 已跑过。
    drop(unsafe { Box::from_raw(ptr.cast::<host::HostFunction>()) });
}

/// 宿主函数类型的 `__get__`（描述符面）：普通函数语义——绑定实例，类级取用返回自身。
///
/// # Safety
///
/// 契约见 `pyawa_core::NativeFn`。
pub(crate) unsafe fn host_function_descriptor_get(
    instance: &Instance,
    this: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(function) = this else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "descriptor '__get__' for 'host_function' objects needs an argument",
        ));
    };
    match args.first() {
        Some(target) if *target != instance.singletons().none() => {
            // SAFETY: 两者都存活；绑定方法各持一份。
            unsafe {
                instance.incref_object(function.as_ptr());
                instance.incref_object(target.as_ptr());
            }
            let method_type = instance.type_named("method").expect("method 类型已登记");
            let bound = instance.alloc(pyawa_core::MethodObject::new(method_type, function, *target));
            Ok(bound.into_raw().cast::<Header>())
        }
        // `__get__(None, owner)` ⇒ 未绑定，交回函数本身（同普通函数）。
        _ => Ok(instance.retain(function)),
    }
}

/// **`host_function` 的 `getattr` 槽**（2026-11-14）：把 `AB-54` 的 `__text_signature__`
/// 与来源模块 `__module__` 两条旁表投影**下沉到本类型**（先前在 `attribute_lookup` 的通用
/// 热路径上做两条名字比较；移到这里后普通对象属性读不再付那两次比较，见 `attribute.rs` 的注）。
///
/// 其余名字交回 `None`（继续走类型字典／实例字典，既有语义不变）。
///
/// # Safety
///
/// `ptr` 必须是本实例里存活的 `host_function` 对象；`instance` 与之匹配。
pub(crate) unsafe fn host_function_getattr(
    ptr: *mut Header,
    name: &str,
    instance: &Instance,
) -> Option<NonNull<Header>> {
    // SAFETY: 调用方保证 ptr 是本类型的存活对象。
    let object = unsafe { NonNull::new_unchecked(ptr) };
    match name {
        "__module__" => {
            let module = instance
                .builtin_function_module(object)
                .unwrap_or_else(|| "builtins".to_owned());
            Some(instance.new_str(&module))
        }
        // 无注册文本签名的宿主函数与参照同形：属性给 `None`（有签名才给字符串）。
        "__text_signature__" => Some(match instance.text_signature(object) {
            Some(signature) => instance.new_str(&signature),
            None => instance.new_none(),
        }),
        _ => None,
    }
}

/// 宿主函数类型的 `__call__` 方法（`AB-54` 的 `inspect` 入口）：**委托**给 call 槽。
///
/// # Safety
///
/// 契约见 `pyawa_core::NativeFn`。
pub(crate) unsafe fn host_function_call_method(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(object) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "宿主函数 __call__ 缺少 self"));
    };
    // SAFETY: 绑定契约保证 object 是本类型的存活对象。
    unsafe { host_function_call(object.as_ptr(), bound, args, kwargs, instance) }
}

/// 宿主函数对象的 `call` 槽（`OM-11`）：实参压栈 → 调 C 函数 → 栈顶就是结果。
///
/// # Safety
///
/// 契约见 `pyawa_core::CallFn`。
pub(crate) unsafe fn host_function_call(
    ptr: *mut Header,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
    instance: &Instance,
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    // SAFETY: 调用方保证 ptr 是本类型的存活对象。
    let host = unsafe { &*ptr.cast::<host::HostFunction>() };
    if !kwargs.is_empty() {
        return Err(pyawa_core::ExecError::Unsupported {
            opcode: 0,
            what: "宿主函数的关键字实参随后补（先按位置传）",
        });
    }
    let Some(mut state) = NonNull::new(host.state) else {
        return Err(pyawa_core::ExecError::Unsupported {
            opcode: 0,
            what: "宿主函数没有所属实例",
        });
    };
    // SAFETY: state 由注册时记录，仍然有效（宿主必须在使用期间不销毁它）。
    let state_ref = unsafe { state.as_mut() };
    if state_ref.diagnostic {
        return Err(pyawa_core::ExecError::Unsupported {
            opcode: 0,
            what: "诊断实例不能调用宿主函数（AB-56）",
        });
    }
    // **`AB-69` ②**：声明过签名的宿主函数 ⇒ **边界运行期检查**（未声明 ⇒ 与今天完全一致 ✓）。
    let typed_signature = state_ref
        .host_typed_signatures
        .iter()
        .find(|signature| same_host_function(signature.function, host.function_pointer()))
        .cloned();
    if let Some(signature) = &typed_signature {
        let param_flags: Vec<u32> = host.params().iter().map(|param| param.flags).collect();
        if let Err(error) = host_signature::check_arguments(
            instance,
            host.host_name(),
            &param_flags,
            signature,
            args,
        ) {
            return Err(error);
        }
    }
    // 把实参压栈（各持一份），随后交给宿主函数
    for argument in args {
        // SAFETY: 调用方保证实参存活。
        unsafe { instance.incref_object(argument.as_ptr()) };
        let pushed = state_ref.stack.push_owned(*argument);
        if pushed != status::PA_OK {
            // SAFETY: 刚压进去的那份。
            unsafe { instance.release_object(argument.as_ptr()) };
            return Err(pyawa_core::ExecError::Unsupported {
                opcode: 0,
                what: "宿主函数调用时栈越界",
            });
        }
    }
    // AB-26：宿主函数内部的 panic 必须被捕获并转成状态码
    let base = state_ref.stack.len() - args.len();
    // **`AB-67`**：回调期间禁止改模块结构（setup 阶段或两次调用之间才行）——本标志由
    // `pa_add_host_module`／`pa_module_*` 检查；C 侧拿回了错误码，不是 UB ✓。
    state_ref.in_host_callback = true;
    // SAFETY: 由注册时的契约保证 function 有效。
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        (host.function)(host.state)
    }))
    .unwrap_or(status::PA_ERR_RUNTIME);
    state_ref.in_host_callback = false;
    // **`AB-74`**：宿主记录了类型化异常 ⇒ 把它作为 guest 异常重抛（优先于状态码/结果）。
    if let Some(exception) = state_ref.host_exception.take() {
        drain_stack(state_ref, base);
        return Err(pyawa_core::raise_object_public(instance, exception));
    }
    // 收栈：宿主函数把结果留在**栈顶**
    let result = match outcome {
        status::PA_OK => {
            let top = state_ref.stack.get(-1).map(|slot| slot.object);
            match top {
                Some(object) if state_ref.stack.len() > base => {
                    // SAFETY: 栈顶持有／借用一份存活引用。
                    unsafe { instance.incref_object(object.as_ptr()) };
                    // 归还宿主函数留下的那些槽
                    drain_stack(state_ref, base);
                    Some(object)
                }
                _ => {
                    drain_stack(state_ref, base);
                    None
                }
            }
        }
        other => {
            drain_stack(state_ref, base);
            // 宿主主动抛错 ⇒ 转成脚本异常（信息已经由宿主 `pa_error` 写进状态）
            return Err(crate::raise_from_state(state_ref, other));
        }
    };
    match result {
        Some(object) => {
            // **`AB-69` ②**：声明了返回类型 ⇒ 边界也核返回（同样归责插件 ✓）。
            if let Some(signature) = &typed_signature {
                if let Err(error) =
                    host_signature::check_return(instance, host.host_name(), signature, object)
                {
                    // SAFETY: 上面刚为结果加了一份引用；错误路径要还掉。
                    unsafe { instance.release_object(object.as_ptr()) };
                    return Err(error);
                }
            }
            Ok(object)
        }
        None => {
            let nil = instance.singletons().none();
            // SAFETY: 单例由实例持有。
            unsafe { instance.incref_object(nil.as_ptr()) };
            Ok(nil)
        }
    }
}

/// 把宿主函数返回的状态码翻成执行错误（`AB-21`／`AB-22`：异常绝不跨边界逃逸）。
pub(crate) fn raise_from_state(state: &pa_state, status: i32) -> pyawa_core::ExecError {
    match status {
        status::PA_ERR_INTERRUPT => pyawa_core::ExecError::Interrupted,
        status::PA_ERR_MEMORY => {
            state.instance.raise_builtin_error("MemoryError", "宿主报告内存不足")
        }
        status::PA_ERR_NOTIMPLEMENTED => pyawa_core::ExecError::Unsupported {
            opcode: 0,
            what: "宿主未提供该能力槽位（CP-5）",
        },
        status::PA_ERR_INVALID => {
            state.instance.raise_builtin_error("TypeError", "宿主报告用法错误（PA_ERR_INVALID）")
        }
        status::PA_ERR_ABI => {
            state.instance.raise_builtin_error("RuntimeError", "ABI 不兼容（PA_ERR_ABI）")
        }
        status::PA_ERR_SYNTAX => {
            state.instance.raise_builtin_error("SyntaxError", "宿主报告编译期错误")
        }
        _ => {
            // 默认按脚本异常处理：信息从状态的 message 取（宿主可用 `pa_error` 写）
            let message = state
                .message
                .as_ref()
                .map(|text| text.to_string_lossy().into_owned())
                .unwrap_or_else(|| "宿主函数抛出异常".to_owned());
            state.instance.raise_builtin_error("RuntimeError", &message)
        }
    }
}

/// 收回宿主函数留下的栈槽（并把 `base` 之上的都归还）。
pub(crate) fn drain_stack(state: &mut pa_state, base: usize) {
    let dropped = state.stack.truncate(base);
    let instance = &state.instance;
    for slot in dropped {
        if slot.owned {
            // SAFETY: 该引用由栈持有。
            unsafe { instance.release_object(slot.object.as_ptr()) };
        }
    }
}

// ---- 宿主类型注册（`AB-35`…`AB-38`）----

/// `pa_newtype(st, name, dealloc, traverse, sig)`：注册宿主类型（`AB-35`／`AB-36`）。
///
/// **栈契约 `+1`**（`AB-59`）：注册成功后**必须**把**类型对象**压栈（不透明句柄，`AB-14`）——
/// 于是"压一次类型、建多个实例"可行，`pa_newhandle` 的 `type` 参数由此取得。
/// **禁止**回传类型指针；**禁止**另立"注册序号"这类第二套标识。
///
/// - 注册为**真实类型**（`OM-14`：禁止另立一套对象表示）；实例载荷是 [`host::HostObject`]
/// - **必须**提供 `dealloc` 与 `traverse`（`AB-36`）；`traverse` 是"上下文 ＋ 回调"形态
///   （C 侧不能传闭包），宿主对每个直接引用调 `visit(句柄, context)`
/// - **默认可被继承**（`AB-37`）：`sig.flags` 里**没有** `PA_TYPE_FINAL` 即允许继承；
///   宿主对象布局固定 ⇒ 实例字典**另行挂载**（本层用 `mark_external_instance_dict`）
/// - `sig` **必须**提供（`AB-36`：注册必须提供签名）
///
/// **`AB-58`**：`payload_size` 是宿主载荷的字节数，**VM 分配、VM 所有**（宿主禁止 `free`）；
/// `pa_newhandle` 把载荷指针经出参交回，宿主必须在对象对脚本可见之前填完。
/// 注册后该类型同时进**模块全局**（按名字，`pa_getglobal` 可取回）与**栈顶**（`AB-59`）。
///
/// # Safety
///
/// 同 [`pa_register`]；`dealloc`／`traverse` 由宿主提供且必须遵守 `OM-34`…`OM-36`／`AB-58`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_newtype(
    state: *mut pa_state,
    name: *const c_char,
    base_index: i32,
    payload_size: usize,
    // **`AB-36`**：C 的 `NULL` 经 `Option<extern fn>` 的 niche 映射为 `None`（函数指针宿主的
    // 标准 FFI 形态）⇒ 可安全判定并当场拒绝，而不是把 NULL 当可调用指针存下来。
    dealloc: Option<host::PaHostDealloc>,
    traverse: Option<host::PaHostTraverse>,
    sig: *const host::pa_sig,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        // **`AB-36`**：`dealloc`／`traverse` **必须**非 NULL（§12.13 #2：当场拒绝并给消息，
        // 不得拖到 `pa_newhandle` 才以空消息失败）。
        let (Some(dealloc), Some(traverse)) = (dealloc, traverse) else {
            state.set_message(
                "`AB-36`：`pa_newtype` 的 `dealloc`／`traverse` 必须非 NULL（宿主类型必须提供生命周期钩子）",
            );
            return status::PA_ERR_INVALID;
        };
        // **`AB-77`**：`base_index == 0` ⇒ 无基类（`object`）；其余按 `AB-9` 栈索引
        // （正/负均可，0 本来就不是合法栈索引）。基类必须是类型对象且非终态。
        let object_type = state
            .instance
            .type_named("object")
            .expect("object 在引导期已登记");
        let base = if base_index == 0 {
            object_type
        } else {
            let Some(slot) = state.stack.get(base_index) else {
                state.set_message("`AB-77`：`base_index` 越界");
                return status::PA_ERR_INVALID;
            };
            if !state.instance.is_type_object(slot.object) {
                state.set_message("`AB-77`：`base_index` 不是类型对象");
                return status::PA_ERR_INVALID;
            }
            let base = slot.object.cast::<pyawa_core::TypeObject>();
            // SAFETY: 刚判过是类型对象，且由注册表持有。
            if unsafe { base.as_ref() }.is_final() {
                state.set_message("`AB-77`：基类被标记为 `PA_TYPE_FINAL`，不可继承");
                return status::PA_ERR_INVALID;
            }
            base
        };
        // AB-36：注册必须提供签名
        // SAFETY: 调用方按契约给出 sig。
        let Some(signature) = (unsafe { host::read_signature(sig) }) else {
            return status::PA_ERR_INVALID;
        };
        // **`AB-52`／M5**：`pa_newtype` 的 `sig` 字符串也按同一解析器**校验**（坏类型表达式
        // 在注册处即拒绝，`TS-54`）；其构造调用不经宿主函数边界，故只校验、不进 `host_typed_signatures`
        // （`.pyi` 仍用原字符串，`AB-53`）。
        if let Err(message) = evaluate_pa_sig_types(state, &signature, Some(state.globals)) {
            state.set_message(&message);
            return status::PA_ERR_INVALID;
        }
        // `AB-37`：`PA_TYPE_FINAL` 反向选择"不可继承"
        let final_type = signature.flags & host::PA_TYPE_FINAL != 0;
        // `AB-58`：instance_size = 头部 ＋ 宿主载荷
        let Some(instance_size) = payload_size.checked_add(pyawa_core::HEADER_SIZE_BYTES) else {
            return status::PA_ERR_MEMORY;
        };
        // 名字要 `&'static str`（TypeObject::name 的临时形态）：泄漏一份
        let static_name: &'static str = Box::leak(text.clone().into_boxed_str());
        let ty = state.instance.new_type(
            static_name,
            instance_size,
            pyawa_core::Slots::new(host::host_object_dealloc)
                .with_traverse(host::host_object_traverse)
                // `OM-14`／`AB-37`：`tp_dealloc` 得能被 Python 覆写（`__del__`）⇒ 挂 Python 级终结器
                .with_finalize(pyawa_core::python_level_finalize),
        );
        // **`AB-77`**：真实继承（覆盖 `new_type` 默认挂的 `object`）；MRO 由 C3 重算。
        if base != object_type
            && state
                .instance
                .register_bases(ty, vec![base])
                .is_none()
        {
            state.set_message("`AB-77`：基类 MRO 不一致（C3 失败）");
            return status::PA_ERR_INVALID;
        }
        // SAFETY: ty 由注册表持有。
        let info = unsafe { ty.as_ref() };
        // `AB-58`／`OM-14`：宿主的 dealloc／traverse 记在**类型对象**上（子类天然共享）
        info.set_host_hooks(dealloc, traverse);
        // `AB-37`：宿主对象布局固定 ⇒ 实例字典**另行挂载**（头部那一格）
        info.mark_external_instance_dict();
        // `PA_TYPE_FINAL`：不可继承（`AB-37`）——记在类型标志上，类创建时据此拒绝
        if final_type {
            info.mark_final();
        }
        // `AB-53`／`AB-54`：注册账本
        state.registrations.push(export::Registration {
            name: text.clone(),
            is_type: true,
            signature: signature.clone(),
            is_final: final_type,
            has_instance_dict: true,
        });
        state.host_types.push(host::RegisteredType {
            ty,
            payload_size,
            dealloc,
            traverse,
        });
        // 注册进模块全局（按名字）：宿主也能按名字取回（`pa_getglobal`）
        set_global_value(state, &text, ty.cast::<Header>());
        // **`AB-59`**：注册成功后**必须**把**类型对象**压栈（不透明句柄）⇒ 栈契约 `+1`。
        // 压一次就能建多个实例；也堵住"注册了却拿不到类型"的缺口。
        let type_value = state.instance.type_value(ty);
        state.stack.push_owned(type_value)
    })
}

