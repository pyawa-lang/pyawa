// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`AB-75`**：给任意对象（类型／实例／模块）装**统一协议钩子** `pa_object_ops`。
///
/// `object_index` 是**栈索引**（`AB-9`，**不消耗**）；`ops == NULL` ⇒ 清除（回到"不派发"）。
/// 每对象一份（类型态与实例态互为独立键；类型态是该类型所有实例的默认，实例态覆盖之）。
/// 回调在注册时**按自带尺寸拷贝**（宿主无需保活）；失败 ⇒ `PA_ERR_INVALID`（`AB-22`）。
///
/// # Safety
///
/// `ops` 要么 `NULL`、要么指向宿主按 `pa.h` 布局给出的 `pa_object_ops`（自带尺寸，界读 `AB-43`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_set_object_ops(
    state: *mut pa_state,
    object_index: i32,
    ops: *const host::pa_type_ops,
) -> i32 {
    boundary(|| unsafe { set_object_ops_impl(state, object_index, ops, false) })
}

/// **`AB-73`**：`pa_set_type_ops` 是 [`pa_set_object_ops`] 的**类型版便捷投影**（`AB-78` 的
/// 等价测试对象）：语义完全等价，只额外要求目标是 `pa_newtype` 注册的宿主类型（历史契约）。
///
/// # Safety
///
/// 同 [`pa_set_object_ops`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_set_type_ops(
    state: *mut pa_state,
    type_index: i32,
    ops: *const host::pa_type_ops,
) -> i32 {
    boundary(|| unsafe { set_object_ops_impl(state, type_index, ops, true) })
}

/// `pa_set_object_ops`／`pa_set_type_ops` 的公共实现（`require_type` 区分投影的类型限定）。
pub(crate) unsafe fn set_object_ops_impl(
    state: *mut pa_state,
    index: i32,
    ops: *const host::pa_type_ops,
    require_type: bool,
) -> i32 {
    let state = state_or!(state);
    let Some(slot) = state.stack.get(index) else {
        state.set_message("`AB-75`：栈索引越界");
        return status::PA_ERR_INVALID;
    };
    if require_type {
        if !state.instance.is_type_object(slot.object) {
            state.set_message("`AB-73`：`type_index` 不是类型对象");
            return status::PA_ERR_INVALID;
        }
        let ty = slot.object.cast::<pyawa_core::TypeObject>();
        // SAFETY: 刚判过是类型对象，且由注册表持有。
        if !unsafe { ty.as_ref() }.is_host_layout() {
            state.set_message("`AB-73`：该类型不是 `pa_newtype` 注册的宿主类型");
            return status::PA_ERR_INVALID;
        }
    }
    // SAFETY: 调用方按契约给出 ops 指针。
    let read = match unsafe { host::read_type_ops(ops) } {
        Ok(read) => read,
        Err(()) => {
            state.set_message("`AB-75`：`pa_object_ops.size` 盖不住 `size` 字段");
            return status::PA_ERR_INVALID;
        }
    };
    match read {
        // `NULL` ⇒ 清空（旧记录留在账本里，随实例释放）。
        None => state.instance.set_object_ops(slot.object, None),
        Some(ops) => {
            let record = Box::new(ObjectOpsRecord { state, ops });
            // `Box` 内容稳定 ⇒ token 在实例销毁前有效（记录由 `object_ops` 账本持有）。
            let token = (&*record as *const ObjectOpsRecord) as usize;
            state.object_ops.push(record);
            let host_ops = pyawa_core::HostObjectOps {
                getattr: ops
                    .getattr_fn
                    .map(|_| host_object_getattr as pyawa_core::HostObjectGetAttr),
                setattr: ops
                    .setattr_fn
                    .map(|_| host_object_setattr as pyawa_core::HostObjectSetAttr),
                await_fn: ops
                    .await_fn
                    .map(|_| host_object_await as pyawa_core::HostObjectAwait),
                await_cancel: ops
                    .await_cancel_fn
                    .map(|_| host_object_await_cancel as pyawa_core::HostObjectAwaitCancel),
                token,
            };
            state.instance.set_object_ops(slot.object, Some(host_ops));
        }
    }
    status::PA_OK
}

/// **`AB-88`** 的 `await` 槽实现：取宿主 token；`PA_OK` 且写 token ⇒ `Some`。
pub(crate) unsafe fn host_object_await(
    pointer: *mut Header,
    instance: &Instance,
    token: usize,
) -> Result<Option<u64>, pyawa_core::ExecError> {
    // SAFETY: 调用方保证 pointer 是存活对象。
    let object = unsafe { NonNull::new_unchecked(pointer) };
    // SAFETY: 对象存活 ⇒ 类型对象由注册表持有。
    let ty = unsafe { object.as_ref() }.ty();
    let info = unsafe { ty.as_ref() };
    // SAFETY: token 只由本模块写入，记录由 `pa_state.object_ops` 持有到实例销毁。
    let record = unsafe { &*(token as *const ObjectOpsRecord) };
    let Some(await_fn) = record.ops.await_fn else {
        return Ok(None);
    };
    let Some(state) = NonNull::new(record.state) else {
        return Ok(None);
    };
    let payload = if info.payload_size() == 0 {
        core::ptr::null_mut()
    } else {
        // SAFETY: 宿主载荷由 VM 分配（`AB-58`），偏移由类型给出。
        unsafe {
            pointer
                .cast::<u8>()
                .add(info.payload_offset())
                .cast::<core::ffi::c_void>()
        }
    };
    let mut token_out: u64 = 0;
    // SAFETY: state 由记录持有、实例存活；回调契约见 `pa.h`。
    let code = unsafe {
        await_fn(
            state.as_ptr(),
            payload,
            record.ops.context,
            &mut token_out,
        )
    };
    match code {
        status::PA_OK => Ok(Some(token_out)),
        status::PA_ERR_NOTFOUND => Ok(None),
        _ => Err(raise_runtime(
            instance,
            "宿主 await 回调返回非 PA_OK（`AB-88`）",
        )),
    }
}

/// **`AB-89`** 的取消槽实现。
pub(crate) unsafe fn host_object_await_cancel(
    pointer: *mut Header,
    instance: &Instance,
    token: usize,
    reason: i32,
) -> Result<(), pyawa_core::ExecError> {
    // SAFETY: 调用方保证 pointer 是存活对象。
    let object = unsafe { NonNull::new_unchecked(pointer) };
    // SAFETY: 对象存活 ⇒ 类型对象由注册表持有。
    let ty = unsafe { object.as_ref() }.ty();
    let info = unsafe { ty.as_ref() };
    // SAFETY: token 只由本模块写入，记录由 `pa_state.object_ops` 持有到实例销毁。
    let record = unsafe { &*(token as *const ObjectOpsRecord) };
    let Some(cancel) = record.ops.await_cancel_fn else {
        return Ok(());
    };
    let Some(state) = NonNull::new(record.state) else {
        return Ok(());
    };
    let payload = if info.payload_size() == 0 {
        core::ptr::null_mut()
    } else {
        // SAFETY: 同上。
        unsafe {
            pointer
                .cast::<u8>()
                .add(info.payload_offset())
                .cast::<core::ffi::c_void>()
        }
    };
    // SAFETY: 同上。
    unsafe { cancel(state.as_ptr(), payload, record.ops.context, reason) };
    instance.retain(instance.singletons().none());
    Ok(())
}

/// **`AB-73`** 的 `getattr` 回退槽实现：把宿主回调接到 VM 的属性通道上。
///
/// 契约：回调 `PA_OK` ⇒ 恰好压入一个值（VM 弹出并作为属性值）；`PA_ERR_NOTFOUND` ⇒
/// `Ok(None)`（VM 继续默认）；其它 ⇒ 脚本可捕获的 `RuntimeError`（**不静默回退**）。
///
/// # Safety
///
/// 槽位契约见 `pyawa_core::HostGetAttrFn`。
pub(crate) unsafe fn host_object_getattr(
    pointer: *mut Header,
    name: &str,
    instance: &Instance,
    token: usize,
) -> Result<Option<NonNull<Header>>, pyawa_core::ExecError> {
    // SAFETY: 调用方保证 pointer 是存活对象。
    let object = unsafe { NonNull::new_unchecked(pointer) };
    // SAFETY: 对象存活 ⇒ 类型对象由注册表持有。
    let ty = unsafe { object.as_ref() }.ty();
    let info = unsafe { ty.as_ref() };
    // SAFETY: 非 0 的 token 只由本模块写入，且记录由 `pa_state.object_ops` 持有到实例销毁。
    let record = unsafe { &*(token as *const ObjectOpsRecord) };
    let Some(getattr_fn) = record.ops.getattr_fn else {
        return Ok(None);
    };
    let Some(mut state) = NonNull::new(record.state) else {
        return Ok(None);
    };
    let payload = if info.payload_size() == 0 {
        core::ptr::null_mut()
    } else {
        // SAFETY: 宿主载荷由 VM 分配（`AB-58`），偏移由类型给出。
        unsafe {
            pointer
                .cast::<u8>()
                .add(info.payload_offset())
                .cast::<core::ffi::c_void>()
        }
    };
    let c_name = CString::new(name).map_err(|_| {
        raise_runtime(
            instance,
            "宿主属性回调的名字里有 NUL（`AB-73`）",
        )
    })?;
    // SAFETY: state 由记录持有、实例存活。
    let before = unsafe { state.as_ref() }.stack.len();
    // SAFETY: `record.state` 是创建该类型的实例；回调契约见 `pa.h`。
    let code = unsafe {
        getattr_fn(
            state.as_ptr(),
            payload,
            c_name.as_ptr(),
            name.len(),
            record.ops.context,
        )
    };
    // SAFETY: state 由记录持有、实例存活。
    let state_ref = unsafe { state.as_mut() };
    match code {
        status::PA_OK => {
            let after = state_ref.stack.len();
            if after != before + 1 {
                // 栈纪律被破坏：把多压的值收掉，再如实报错（不静默）。
                while state_ref.stack.len() > before {
                    if let Some(extra) = state_ref.stack.pop_slot() {
                        if extra.owned {
                            // SAFETY: 槽位持有这份引用。
                            unsafe {
                                state_ref.instance.release_object(extra.object.as_ptr())
                            };
                        }
                    }
                }
                return Err(raise_runtime(
                    instance,
                    "宿主属性回调返回 `PA_OK` 但压栈个数不是 1（`AB-73`）",
                ));
            }
            let Some(slot) = state_ref.stack.pop_slot() else {
                return Err(raise_runtime(
                    instance,
                    "宿主属性回调返回 `PA_OK` 但没有值（`AB-73`）",
                ));
            };
            if !slot.owned {
                // SAFETY: 借用槽位；交回给调用方前要持有。
                unsafe { state_ref.instance.incref_object(slot.object.as_ptr()) };
            }
            // **`AB-73` 绑定**：`getattr_fn` 返回的是**宿主函数对象** ⇒ 包成绑定方法
            // （实例自动作第一个实参）。`pa_sig` 因此**含 `self`**；显式 `obj.m(obj, x)` 会多传
            // 一个实参 ⇒ 实参个数/边界检查如实报错（不做双形态猜测）。
            // SAFETY: slot.object 是从栈上弹出的存活对象。
            let value_type = unsafe { slot.object.as_ref() }.ty();
            if let Some(host_function_type) = state_ref.host_function_type {
                if value_type == host_function_type {
                    let method_type = match state_ref.host_bound_method_type {
                        Some(method_type) => method_type,
                        None => {
                            let method_type = state_ref.instance.new_type(
                                "host_bound_method",
                                core::mem::size_of::<host::HostBoundMethod>(),
                                pyawa_core::Slots::new(host_bound_method_dealloc)
                                    .with_traverse(host_bound_method_traverse)
                                    .with_clear(host_bound_method_clear)
                                    .with_call(host_bound_method_call),
                            );
                            state_ref.host_bound_method_type = Some(method_type);
                            method_type
                        }
                    };
                    // SAFETY: object 是当前存活实例，先持有一份交给绑定方法。
                    unsafe { state_ref.instance.incref_object(object.as_ptr()) };
                    let bound = state_ref.instance.alloc(host::HostBoundMethod::new(
                        method_type,
                        slot.object,
                        object,
                        state.as_ptr(),
                    ));
                    return Ok(Some(bound.into_raw().cast::<Header>()));
                }
            }
            Ok(Some(slot.object))
        }
        status::PA_ERR_NOTFOUND => Ok(None),
        other => Err(raise_runtime(
            instance,
            &format!("宿主属性回调失败（状态码 {other}；`AB-73`）"),
        )),
    }
}

/// **`AB-73`** 绑定方法对象（`HostBoundMethod`）的 `dealloc`：只释放载荷本身。
///
/// # Safety
///
/// 槽位契约见 `pyawa_core::Slots`。
pub(crate) unsafe fn host_bound_method_dealloc(ptr: *mut Header) {
    // 子引用由 `clear` 释放（`OM-14`／`OM-20` 的分工）。
    unsafe { pyawa_core::free_fixed_layout(ptr) };
}

pub(crate) unsafe fn host_bound_method_traverse(
    ptr: *mut Header,
    visit: &mut dyn FnMut(*mut Header),
) {
    // SAFETY: 调用方保证 ptr 是本类型的存活对象。
    let method = unsafe { &*ptr.cast::<host::HostBoundMethod>() };
    visit(method.function().as_ptr());
    visit(method.receiver().as_ptr());
}

pub(crate) unsafe fn host_bound_method_clear(ptr: *mut Header, instance: &Instance) {
    // SAFETY: 同上。
    let method = unsafe { &*ptr.cast::<host::HostBoundMethod>() };
    // SAFETY: 两份引用都由本对象持有。
    unsafe {
        instance.release_object(method.function().as_ptr());
        instance.release_object(method.receiver().as_ptr());
    }
}

/// **`AB-73`**：绑定方法的 `call` 槽——把接收者前插到实参表，再走宿主函数的调用路径
/// （边界检查看到的正是 `pa_sig` 声明的完整形参，含 `self`）。
///
/// # Safety
///
/// 契约见 `pyawa_core::CallFn`。
pub(crate) unsafe fn host_bound_method_call(
    ptr: *mut Header,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
    instance: &Instance,
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    // SAFETY: 调用方保证 ptr 是本类型的存活对象。
    let method = unsafe { &*ptr.cast::<host::HostBoundMethod>() };
    let mut combined: Vec<NonNull<Header>> = Vec::with_capacity(args.len() + 1);
    combined.push(method.receiver());
    combined.extend_from_slice(args);
    // SAFETY: 函数对象由本对象持有、存活；`combined` 借用视图。
    unsafe {
        host_function_call(
            method.function().as_ptr(),
            None,
            &combined,
            kwargs,
            instance,
        )
    }
}

/// **`AB-73`** 的 `setattr` 回退槽实现：值以**借用**槽压栈（`value_index = -1`），
/// 回调**不消耗**它；`PA_OK` ⇒ 宿主已处理（VM 归还传入值的那份引用）；`PA_ERR_NOTFOUND` ⇒
/// 未处理（VM 继续默认写）；其它 ⇒ 脚本可捕获 `RuntimeError`（**不静默回退**）。
///
/// # Safety
///
/// 槽位契约见 `pyawa_core::HostSetAttrFn`。
pub(crate) unsafe fn host_object_setattr(
    pointer: *mut Header,
    name: &str,
    value: Option<NonNull<Header>>,
    instance: &Instance,
    token: usize,
) -> Result<bool, pyawa_core::ExecError> {
    // `AB-73` 没有 delete 回调（`__delattr__` 不在本层）⇒ 删除原样交回默认。
    let Some(value) = value else {
        return Ok(false);
    };
    // SAFETY: 调用方保证 pointer 是存活对象。
    let object = unsafe { NonNull::new_unchecked(pointer) };
    // SAFETY: 对象存活 ⇒ 类型对象由注册表持有。
    let ty = unsafe { object.as_ref() }.ty();
    let info = unsafe { ty.as_ref() };
    // SAFETY: 同 getattr 钩子（记录由 `pa_state.object_ops` 持有到实例销毁）。
    let record = unsafe { &*(token as *const ObjectOpsRecord) };
    let Some(setattr_fn) = record.ops.setattr_fn else {
        return Ok(false);
    };
    let Some(mut state) = NonNull::new(record.state) else {
        return Ok(false);
    };
    let payload = if info.payload_size() == 0 {
        core::ptr::null_mut()
    } else {
        // SAFETY: 宿主载荷由 VM 分配（`AB-58`），偏移由类型给出。
        unsafe {
            pointer
                .cast::<u8>()
                .add(info.payload_offset())
                .cast::<core::ffi::c_void>()
        }
    };
    // SAFETY: state 由记录持有、实例存活。
    let state_ref = unsafe { state.as_mut() };
    let c_name = CString::new(name).map_err(|_| {
        raise_runtime(instance, "宿主属性回调的名字里有 NUL（`AB-73`）")
    })?;
    let before = state_ref.stack.len();
    // 值以**借用**槽压栈（回调不得消耗，`AB-9`／`AB-15`）。
    if state_ref.stack.push_borrowed(value) != status::PA_OK {
        return Err(raise_runtime(instance, "宿主属性回调的栈已满（`AB-73`）"));
    }
    // SAFETY: 回调契约见 `pa.h`。
    let code = unsafe {
        setattr_fn(
            state.as_ptr(),
            payload,
            c_name.as_ptr(),
            name.len(),
            -1,
            record.ops.context,
        )
    };
    // 恢复栈：回调只许读 `-1`，不许压/弹（多出来的按持有释放；被弹掉 ⇒ 宿主违约，如实报错）。
    if state_ref.stack.len() < before + 1 {
        return Err(raise_runtime(
            instance,
            "宿主属性回调弹掉了栈上的值（`AB-73`）",
        ));
    }
    while state_ref.stack.len() > before {
        if let Some(extra) = state_ref.stack.pop_slot() {
            if extra.owned {
                // SAFETY: 槽位持有这份引用。
                unsafe { state_ref.instance.release_object(extra.object.as_ptr()) };
            }
        }
    }
    match code {
        status::PA_OK => Ok(true),
        status::PA_ERR_NOTFOUND => Ok(false),
        other => Err(raise_runtime(
            instance,
            &format!("宿主属性回调失败（状态码 {other}；`AB-73`）"),
        )),
    }
}

/// 造一条**脚本侧可捕获**的 `RuntimeError`（`AB-73` 的"不得静默回退"落点）。
pub(crate) fn raise_runtime(instance: &Instance, message: &str) -> pyawa_core::ExecError {
    instance.raise_builtin_error("RuntimeError", message)
}

/// **`AB-74`**：宿主抛**带类型**的异常（`SPEC-c-abi.md` 的 `AB-74`）。
///
/// `type_index` 是**栈索引**（`AB-9`），指向一个**类型对象**（不消耗），该类型必须是
/// `BaseException` 的子类；VM 以该类型＋一个 `str` 实参（消息）**按普通构造语义**实例化并记录；
/// 成功返回 **`PA_ERR_RUNTIME`**（宿主函数应直接 `return` 它），VM 在边界处把它作为 guest 异常
/// 重抛（`except <类型>` 可捕获、traceback 不含跨边界帧）。非法 `type_index`／非异常类型／
/// 非 UTF-8 消息 ⇒ `PA_ERR_INVALID`（`AB-22`）。
///
/// # Safety
///
/// `msg` 要么 `NULL`、要么可读 `len` 字节（`len < 0` ⇒ 以 NUL 结尾计长）；`state` 按 `AB-57`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_raise_host_exception(
    state: *mut pa_state,
    type_index: i32,
    msg: *const c_char,
    len: isize,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(slot) = state.stack.get(type_index) else {
            state.set_message("`AB-74`：`type_index` 越界");
            return status::PA_ERR_INVALID;
        };
        if !state.instance.is_type_object(slot.object) {
            state.set_message("`AB-74`：`type_index` 不是类型对象");
            return status::PA_ERR_INVALID;
        }
        let ty = slot.object.cast::<pyawa_core::TypeObject>();
        let Some(base_exception) = state.instance.type_named("BaseException") else {
            state.set_message("`AB-74`：引导期没有 `BaseException`");
            return status::PA_ERR_RUNTIME;
        };
        if !state.instance.is_subtype(ty, base_exception) {
            state.set_message("`AB-74`：`type_index` 不是 `BaseException` 的子类");
            return status::PA_ERR_INVALID;
        }
        // 消息：`NULL` ⇒ 空串；`len < 0` ⇒ 以 NUL 结尾计长；否则恰好 `len` 字节（UTF-8）。
        let message = if msg.is_null() {
            String::new()
        } else if len < 0 {
            // SAFETY: 调用方保证 NUL 结尾。
            match unsafe { host::read_c_string(msg, 4096) } {
                Some(text) => text,
                None => {
                    state.set_message("`AB-74`：`msg` 超长或非法");
                    return status::PA_ERR_INVALID;
                }
            }
        } else {
            // SAFETY: 调用方保证至少 len 字节可读。
            let bytes = unsafe { core::slice::from_raw_parts(msg.cast::<u8>(), len as usize) };
            match String::from_utf8(bytes.to_vec()) {
                Ok(text) => text,
                Err(_) => {
                    state.set_message("`AB-74`：`msg` 不是合法 UTF-8");
                    return status::PA_ERR_INVALID;
                }
            }
        };
        // 按普通构造语义实例化（`MyError(msg)`）：用户 `__init__` 抛错 ⇒ 那个异常作为 guest 异常。
        let text = state.instance.new_str(&message);
        let instantiated = pyawa_core::call_value(&state.instance, slot.object, &[text], &[]);
        // SAFETY: text 是本函数持有的新引用（call_value 借用实参）。
        unsafe { state.instance.release_object(text.as_ptr()) };
        match instantiated {
            Ok(exception) => {
                if let Some(previous) = state.host_exception.replace(exception) {
                    // SAFETY: 旧记录由本状态持有。
                    unsafe { state.instance.release_object(previous.as_ptr()) };
                }
                status::PA_ERR_RUNTIME
            }
            Err(error) => {
                // 构造失败：把构造异常也记录为宿主异常（guest 侧同样可捕获）；其它错误如实报。
                if let pyawa_core::ExecError::Raised { exception } = &error {
                    let pointer = exception.get();
                    // SAFETY: 异常存活；记录要自己一份。
                    unsafe { state.instance.incref_object(pointer.as_ptr()) };
                    if let Some(previous) = state.host_exception.replace(pointer) {
                        // SAFETY: 旧记录由本状态持有。
                        unsafe { state.instance.release_object(previous.as_ptr()) };
                    }
                    // `error` 的 Drop 归还 `Err` 那份（`pending` 槽由下一次 raise 覆盖）。
                    status::PA_ERR_RUNTIME
                } else {
                    state.set_message("`AB-74`：实例化宿主异常失败");
                    status::PA_ERR_RUNTIME
                }
            }
        }
    })
}

/// `pa_destroy(pa_state *state)`：销毁实例（`AB-57`：**释放实例本身**）。
///
/// 此后 `pa_state *` **不可用**（禁止解引用或复用），实例内全部句柄同时失效（`AB-18`）。
/// 宿主**必须**在 `pa_create` 交出实例时（哪怕状态码是 `PA_ERR_ABI`）调用它（`AB-56`）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回、且**尚未**销毁的指针（或 `NULL`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_destroy(state: *mut pa_state) -> i32 {
    boundary(|| {
        if state.is_null() {
            return status::PA_ERR_INVALID;
        }
        // SAFETY: 由调用方保证这是 pa_create 交回且尚未销毁的指针。
        let state = unsafe { &mut *state };
        // **AB-89**：销毁仍有挂起宿主 awaitable ⇒ 通知 DESTROY（然后释放实例）。
        state.instance.cancel_host_awaits(1); // PA_AWAIT_CANCEL_DESTROY
        if let Some(exception) = state.host_exception.take() {
            // SAFETY: 记录持有那份引用。
            unsafe { state.instance.release_object(exception.as_ptr()) };
        }
        drop(unsafe { Box::from_raw(state) });
        status::PA_OK
    })
}

/// `pa_interrupt(pa_state *state)`：请求中断；执行类函数随即返回 `PA_ERR_INTERRUPT`
/// （`AB-5`①；中断状态**按实例**存，`CX-3`）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_interrupt(state: *mut pa_state) -> i32 {
    boundary(|| {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return status::PA_ERR_INVALID;
        };
        if state.diagnostic {
            // `AB-56`：诊断实例只有 pa_errmsg／pa_destroy 可用
            return status::PA_ERR_ABI;
        }
        state.instance.request_interrupt();
        status::PA_OK
    })
}

/// `pa_clear_interrupt(pa_state *state)`：清掉本实例的中断请求（`AB-92`）。
///
/// 配套 `pa_interrupt`：宿主在一个任务返回 `PA_ERR_INTERRUPT` 后，清掉实例级中断，
/// 才能继续驱动同实例的其他协程（中断状态按实例存，不清会波及其他任务）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_clear_interrupt(state: *mut pa_state) -> i32 {
    boundary(|| {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return status::PA_ERR_INVALID;
        };
        if state.diagnostic {
            return status::PA_ERR_ABI;
        }
        state.instance.clear_interrupt();
        status::PA_OK
    })
}

// ---- 执行（`§15.3` 的 `pa_exec_*`；`AB-7`／`AB-60`）----

/// **`AB-60`**：`mode` 的取值域——**只有**这两个串（大小写敏感、全串匹配、**不接受别名**）。
///
/// 返回 `None` ＝ 不合法（含空串与 `NULL`，调用点返 `PA_ERR_INVALID`）。
pub(crate) fn exec_mode(text: &str) -> Option<Mode> {
    match text {
        "python" => Some(Mode::PurePython),
        "pyawa" => Some(Mode::Extension),
        _ => None,
    }
}

/// 读一段源码：`length < 0` ⇒ 按 NUL 结尾算（口径与 [`pa_pushstring`] 一致）。///
/// # Safety
///
/// `source` 要么是 `NULL`（且 `length <= 0`），要么指向 `length` 字节可读
/// （`length < 0` 时须 NUL 结尾）。
pub(crate) unsafe fn read_source(source: *const c_char, length: isize) -> Option<String> {
    let bytes: &[u8] = if source.is_null() {
        if length > 0 {
            return None;
        }
        &[]
    } else if length < 0 {
        // SAFETY: 调用方保证 NUL 结尾。
        unsafe { core::ffi::CStr::from_ptr(source) }.to_bytes()
    } else {
        // SAFETY: 调用方保证 length 字节可读。
        unsafe { core::slice::from_raw_parts(source.cast::<u8>(), length as usize) }
    };
    String::from_utf8(bytes.to_vec()).ok()
}

/// **脚本语义**：模块全局里 `__name__` 未绑定时补 `"__main__"`（`python3 -c`／脚本同款）。
///
/// 缺了它，类体序言里的 `LOAD_NAME __name__` 会报 `NameError` —— 这是 M2 对拍 harness 抓到的
/// 第一处**可观察语义缺口**（`crates/pyawa-abi/tests/conformance.rs` 的 `class_attr` 用例）。
/// 宿主自己绑过就**不覆盖**（导入系统将来会用模块真名）。
pub(crate) fn ensure_module_name(state: &mut pa_state) {
    let present = {
        // SAFETY: globals 由本状态持有，存活。
        let mapping = unsafe { &*state.globals.as_ptr().cast::<DictObject>() };
        mapping
            .entries()
            .iter()
            .any(|(key, _)| str_equals(&state.instance, *key, "__name__"))
    };
    if present {
        return;
    }
    let value = state.instance.new_str("__main__");
    set_global_value(state, "__name__", value);
    // `set_global_value` 给字典留了它自己那份；本函数这份要还（`OM-16`）
    // SAFETY: value 是本函数刚建的新引用。
    unsafe { state.instance.release_object(value.as_ptr()) };
}

/// **`sys.modules["__main__"]`** ✓（task-20 第 2 轮）：脚本跑之前把**脚本模块对象**登记进模块表 ✓
/// —— 命名空间**就是** `state.globals` ✓（同一份 ✓，`Lib/traceback.py` 一族要它 ✓）。
pub(crate) fn install_main_module(state: &mut pa_state) {
    let Some(modules) = state.instance.modules() else {
        return;
    };
    let Some(module_type) = state.instance.type_named("module") else {
        return;
    };
    // 已经在表里就不动 ✓（宿主自己绑过 `__main__` 的场合 ✓）。
    if state.instance.dict_get(modules, "__main__").is_some() {
        return;
    }
    // SAFETY: globals 由本状态持有，存活；模块对象要与它**共用**命名空间 ⇒ 自己留一份引用 ✓。
    unsafe { state.instance.incref_object(state.globals.as_ptr()) };
    let module = state
        .instance
        .alloc(pyawa_core::AttributeObject::new(
            module_type,
            core::cell::RefCell::new(Some(state.globals)),
        ))
        .into_raw()
        .cast::<pyawa_core::Header>();
    state.instance.dict_set(modules, "__main__", module);
}

/// 执行类错误的**状态码**：能表达"未接线"的走 `PA_ERR_NOTIMPLEMENTED`
/// （`AB-22`：与"已实现但拒绝"必须区分），脚本异常走 `PA_ERR_RUNTIME`（`AB-21`：异常不跨边界）。
pub(crate) fn exec_error_status(error: &ExecError) -> i32 {
    match error {
        ExecError::NotImplemented { .. }
        | ExecError::Unsupported { .. }
        | ExecError::UnboundLocal { .. } => status::PA_ERR_NOTIMPLEMENTED,
        ExecError::Interrupted => status::PA_ERR_INTERRUPT,
        ExecError::Raised { .. } => status::PA_ERR_RUNTIME,
        ExecError::Decode(_) | ExecError::Frame(_) | ExecError::FellOffEnd => status::PA_ERR_RUNTIME,
        // **不该逃到 ABI 边界**（`PLAN §12.22` S2／A-2a 的内部信号；`execute` 驱动会消费它们）
        // ⇒ 如实当内部错误。
        ExecError::DeferredScriptCall { .. }
        | ExecError::DeferredGeneratorSend { .. }
        | ExecError::DeferredGeneratorIter { .. }
        | ExecError::DeferredGeneratorNext { .. }
        | ExecError::SuspendScriptCall { .. } => status::PA_ERR_RUNTIME,
    }
}

/// 执行类错误的**诊断文本**：如实说"哪一件没接线"，**绝不**假造 Python 消息。
pub(crate) fn exec_error_text(error: &ExecError) -> String {
    match error {
        ExecError::NotImplemented { opcode } => format!("指令 {opcode} 尚未接线"),
        ExecError::Unsupported { opcode, what } => {
            format!("指令 {opcode} 的这个形态尚未接线：{what}")
        }
        ExecError::UnboundLocal { slot } => {
            format!("局部槽 {slot} 未绑定（UnboundLocalError 未接线）")
        }
        ExecError::Decode(error) => format!("码元解码失败：{error:?}"),
        ExecError::Frame(error) => format!("帧操作失败：{error:?}"),
        ExecError::FellOffEnd => "码元跑完却没有 RETURN_VALUE".to_owned(),
        ExecError::Interrupted => "执行被中断".to_owned(),
        ExecError::Raised { .. } => "脚本抛出异常".to_owned(),
        ExecError::DeferredScriptCall { .. } => {
            "内部错误：延迟脚本调用逃逸到 ABI 边界（驱动未消费）".to_owned()
        }
        ExecError::DeferredGeneratorSend { .. } => {
            "内部错误：延迟生成器委托逃逸到 ABI 边界（驱动未消费）".to_owned()
        }
        ExecError::SuspendScriptCall { .. } => {
            "内部错误：挂起子调用逃逸到 ABI 边界（驱动未消费）".to_owned()
        }
        ExecError::DeferredGeneratorIter { .. } => {
            "内部错误：生成器迭代委托逃逸到 ABI 边界（驱动未消费）".to_owned()
        }
        ExecError::DeferredGeneratorNext { .. } => {
            "内部错误：生成器 next 委托逃逸到 ABI 边界（驱动未消费）".to_owned()
        }
    }
}

/// **`AB-61`**：`pa_options`——**尺寸标记**结构（首字段 `size`，惯例同 `AB-43`／`AB-51`）。
///
/// 以后追加字段**不改签名**：运行时按 `min(宿主 size, 自身 size)` 有界读。
#[repr(C)]
pub struct pa_options {
    /// 本结构体的字节数（宿主编译时的值）。
    pub size: usize,
    /// **检查档位**（`TS-31`）：`0` ＝ 浅层（`TS-31` 的默认）、`1` ＝ 深层。
    pub check_tier: u32,
    /// **优化级**（`IM-19`）：`0` ＝ 默认；本层没有优化器 ⇒ 目前不改发射（口径见 `compile`）。
    pub optimization: u32,
}

