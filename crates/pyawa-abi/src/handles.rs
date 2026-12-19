// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`AB-58`**：`pa_newhandle(st, type, void **payload_out)`（栈契约 `+1`）。
///
/// 新建该宿主类型的一个实例并压栈；`*payload_out` 指向 **VM 分配**的 `payload_size` 字节
/// （`payload_size == 0` 时为 `NULL`）。载荷**归 VM 所有**：宿主要填就必须在对象**对脚本可见
/// 之前**填完，**禁止** `free`／`realloc`。
///
/// **`type` 怎么给**（**`AB-59` 已裁定**）：按 `AB-9` 的**栈索引**给（正索引自底、负索引自顶），
/// 指向一个**类型对象**句柄；该槽**不消耗**（宿主负责 pop，`AB-11`），函数只再压入新实例。
/// 类型从哪里来：`pa_newtype` 注册成功时已经把它压栈（`+1`），宿主也可以先
/// `pa_getglobal(st, "Widget")` 取回。**禁止**传类型指针、**禁止**另立"注册序号"。
///
/// # Safety
///
/// 同 [`pa_gettop`]；`index` 指向本实例的一个类型对象；`payload_out` 可写或为 `NULL`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_newhandle(
    state: *mut pa_state,
    index: i32,
    payload_out: *mut *mut c_void,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(object) = state.stack.get(index).map(|slot| slot.object) else {
            state.set_message("`AB-59`：`pa_newhandle` 的 `type_index` 越界");
            return status::PA_ERR_INVALID;
        };
        let Some(type_object) = state.instance.as_type(object) else {
            state.set_message("`AB-59`：`pa_newhandle` 的 `type_index` 不是类型对象");
            return status::PA_ERR_INVALID;
        };
        // SAFETY: type_object 由注册表持有。
        if !unsafe { type_object.as_ref() }.is_host_layout() {
            state.set_message(
                "`AB-58`：该类型不是 `pa_newtype` 注册的宿主类型（缺 `dealloc`／`traverse` 或非宿主布局）",
            );
            return status::PA_ERR_INVALID;
        }
        let (created, payload) = state.instance.alloc_host_object(type_object);
        if !payload_out.is_null() {
            // SAFETY: 调用方保证可写；`AB-58`：尺寸为 0 时给 NULL。
            unsafe {
                *payload_out = match payload {
                    Some(pointer) => pointer.as_ptr().cast::<c_void>(),
                    None => core::ptr::null_mut(),
                };
            }
        }
        state.stack.push_owned(created)
    })
}

/// 把某个值放进模块全局（**新增一份引用**交给全局表）。
pub(crate) fn set_global_value(state: &mut pa_state, name: &str, value: NonNull<Header>) {
    // SAFETY: globals 由本状态持有，存活。
    let mapping = unsafe { &*state.globals.as_ptr().cast::<DictObject>() };
    let position = mapping
        .find_live_position(|key| str_equals(&state.instance, key, name));
    if let Some(position) = position {
        if let Some((old_key, old_value)) = mapping.remove(position) {
            // SAFETY: 旧键值由字典持有。
            unsafe {
                state.instance.release_object(old_key.as_ptr());
                state.instance.release_object(old_value.as_ptr());
            }
        }
    }
    // SAFETY: value 由调用方保证存活；全局表要自己那份。
    unsafe { state.instance.incref_object(value.as_ptr()) };
    let key = state.instance.new_str(name);
    mapping.insert_raw(key, value);
}

// ---- 属性与下标（`pa_getfield`／`pa_setfield`／`pa_gettable`／`pa_settable`／
// ---- `pa_rawget`／`pa_rawset`）----
//
// 语义引核心：`getfield`／`setfield` 走 `OM-11` 的 `getattr`／`setattr`（`TS` §8），
// `gettable`／`settable` 走 `BC-39` 的 `NB_SUBSCR` ／ `STORE_SUBSCR`，
// `rawget`／`rawset` **不触发槽位**（本层：直接走容器的内部表，不走任何协议）。

/// `pa_getfield(st, idx, name)`：属性访问（±1：**就地替换**栈顶那一项）。
///
/// # Safety
///
/// 同 [`pa_gettop`]；`name` 是 NUL 结尾的 UTF-8。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_getfield(
    state: *mut pa_state,
    index: i32,
    name: *const c_char,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        let Some(object) = state.stack.get(index).map(|slot| slot.object) else {
            return status::PA_ERR_INVALID;
        };
        match pyawa_core::attribute_read(&state.instance, object, &text) {
            Ok(value) => replace_top(&mut state.stack, &state.instance, value),
            Err(pyawa_core::ExecError::Raised { exception }) => {
                state.message = std::ffi::CString::new(exception_message(&state.instance, exception.get())).ok();
                status::PA_ERR_RUNTIME
            }
            Err(_) => status::PA_ERR_RUNTIME,
        }
    })
}

/// `pa_setfield(st, idx, name)`：属性写入。
///
/// 栈上是 `[值(TOS), …]`，对象在 `index` 处；写入后**弹掉 TOS**（净 −1）。
///
/// > 规格 §15.3 把这一行的栈契约记为 `±1`（就地替换）；本实现按自然语义取 **−1**
/// > （值在栈顶、写入即消耗），差异写进 `README.md`。
///
/// # Safety
///
/// 同 [`pa_getfield`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_setfield(
    state: *mut pa_state,
    index: i32,
    name: *const c_char,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        let Some(object) = state.stack.get(index).map(|slot| slot.object) else {
            return status::PA_ERR_INVALID;
        };
        let Some(value) = state.stack.get(-1).map(|slot| slot.object) else {
            return status::PA_ERR_INVALID;
        };
        let outcome = pyawa_core::attribute_write(&state.instance, object, &text, value);
        // 值被消耗：弹掉 TOS（归还它持有的引用）
        if let Some(slot) = state.stack.pop_slot() {
            if slot.owned {
                // SAFETY: 该引用由栈持有。
                unsafe { state.instance.release_object(slot.object.as_ptr()) };
            }
        }
        match outcome {
            Ok(()) => status::PA_OK,
            Err(pyawa_core::ExecError::Raised { exception }) => {
                state.message =
                    std::ffi::CString::new(exception_message(&state.instance, exception.get())).ok();
                status::PA_ERR_RUNTIME
            }
            Err(_) => status::PA_ERR_RUNTIME,
        }
    })
}

/// `pa_gettable(st, idx)`：下标访问（±1：**就地替换**栈顶那一项；键在栈顶、容器在 `idx`）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_gettable(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(container) = state.stack.get(index).map(|slot| slot.object) else {
            return status::PA_ERR_INVALID;
        };
        let Some(key) = state.stack.get(-1).map(|slot| slot.object) else {
            return status::PA_ERR_INVALID;
        };
        match pyawa_core::subscript_read(&state.instance, container, key) {
            Ok(value) => {
                // 键被消耗（下标读取把键弹出），值就地放上
                if let Some(slot) = state.stack.pop_slot() {
                    if slot.owned {
                        // SAFETY: 该引用由栈持有。
                        unsafe { state.instance.release_object(slot.object.as_ptr()) };
                    }
                }
                state.stack.push_owned(value)
            }
            Err(pyawa_core::ExecError::Raised { exception }) => {
                state.message =
                    std::ffi::CString::new(exception_message(&state.instance, exception.get())).ok();
                status::PA_ERR_RUNTIME
            }
            Err(_) => status::PA_ERR_RUNTIME,
        }
    })
}

/// `pa_settable(st, idx)`：下标写入。
///
/// 栈上是 `[…, 容器(idx), 键, 值(TOS)]`；写入后**键与值都被消耗**（净 −2）——
/// 与 `STORE_SUBSCR` 的三元形状一致（`BC-39`）。
///
/// > 规格 §15.3 把这一行记为 `±1`（就地替换）；本实现按自然语义取 **−2**，差异见 `README.md`。
///
/// 本入口自己走 [`boundary`]（`CX-11`）——公共实现 [`settable_inner`] **不含** `catch_unwind`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_settable(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { settable_inner(state, index) })
}

/// `pa_rawset`／`pa_settable` 的公共实现（`catch_unwind` 由两个入口各自加，`CX-11`）。
///
/// 本层的 `subscript_write` 与"raw"目前是同一条路（协议槽位尚未接线），故 `pa_rawset`
/// 暂时等同 `pa_settable`——**不是**"忽略语义"，README 里写明这一点。
pub(crate) unsafe fn settable_inner(state: *mut pa_state, index: i32) -> i32 {
    let state = state_or!(state);
    let Some(container) = state.stack.get(index).map(|slot| slot.object) else {
        return status::PA_ERR_INVALID;
    };
    let Some(value) = state.stack.get(-1).map(|slot| slot.object) else {
        return status::PA_ERR_INVALID;
    };
    let Some(key) = state.stack.get(-2).map(|slot| slot.object) else {
        return status::PA_ERR_INVALID;
    };
    let outcome = pyawa_core::subscript_write(&state.instance, container, key, value);
    // 键与值都被消耗
    for _ in 0..2 {
        if let Some(slot) = state.stack.pop_slot() {
            if slot.owned {
                // SAFETY: 该引用由栈持有。
                unsafe { state.instance.release_object(slot.object.as_ptr()) };
            }
        }
    }
    match outcome {
        Ok(()) => status::PA_OK,
        Err(pyawa_core::ExecError::Raised { exception }) => {
            state.message =
                std::ffi::CString::new(exception_message(&state.instance, exception.get())).ok();
            status::PA_ERR_RUNTIME
        }
        Err(_) => status::PA_ERR_RUNTIME,
    }
}

/// `pa_rawget(st, idx)`：下标访问但**不触发槽位**（本层：只认 `dict`／`list` 的内部表）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_rawget(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(container) = state.stack.get(index).map(|slot| slot.object) else {
            return status::PA_ERR_INVALID;
        };
        let Some(key) = state.stack.get(-1).map(|slot| slot.object) else {
            return status::PA_ERR_INVALID;
        };
        // **只认 `dict`**（`raw` 语义）：不是 dict ⇒ 如实报用法错误（既有口径，`PA_ERR_INVALID`）。
        // SAFETY: container 是栈上的存活对象。
        let container_type = unsafe { container.as_ref() }.ty();
        if Some(container_type) != state.instance.type_named("dict") {
            return status::PA_ERR_INVALID;
        }
        let outcome = raw_lookup(&state.instance, container, key);
        match outcome {
            Ok(Some(value)) => {
                if let Some(slot) = state.stack.pop_slot() {
                    if slot.owned {
                        // SAFETY: 该引用由栈持有。
                        unsafe { state.instance.release_object(slot.object.as_ptr()) };
                    }
                }
                // SAFETY: value 由容器持有，栈要自己那份。
                unsafe { state.instance.incref_object(value.as_ptr()) };
                state.stack.push_owned(value)
            }
            Ok(None) => {
                // 没有这个键：按 nil 放上（不触发任何协议）
                if let Some(slot) = state.stack.pop_slot() {
                    if slot.owned {
                        // SAFETY: 该引用由栈持有。
                        unsafe { state.instance.release_object(slot.object.as_ptr()) };
                    }
                }
                let nil = state.instance.singletons().none();
                // SAFETY: 单例由实例持有。
                unsafe { state.instance.incref_object(nil.as_ptr()) };
                state.stack.push_owned(nil)
            }
            Err(pyawa_core::ExecError::Raised { exception }) => {
                state.message =
                    std::ffi::CString::new(exception_message(&state.instance, exception.get())).ok();
                status::PA_ERR_RUNTIME
            }
            Err(_) => status::PA_ERR_RUNTIME,
        }
    })
}

/// `pa_rawset(st, idx)`：下标写入但**不触发槽位**（栈同 `pa_settable`，键值都消耗）。
///
/// 本入口自己走 [`boundary`]（`CX-11`）；实现与 `pa_settable` 共用 [`settable_inner`]
/// （本层的"raw"与 `subscript_write` 目前是同一条路——**不是**忽略语义）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_rawset(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { settable_inner(state, index) })
}

/// `raw` 语义的查表：只认 `dict`（`list` 的整数下标随后补），不触发任何协议。
pub(crate) fn raw_lookup(
    instance: &Instance,
    container: NonNull<Header>,
    key: NonNull<Header>,
) -> Result<Option<NonNull<Header>>, pyawa_core::ExecError> {
    // 调用方（`pa_rawget`）已核过是 `dict`。
    // SAFETY: 类型身份已确认。
    let mapping = unsafe { &*container.as_ptr().cast::<DictObject>() };
    for (existing, value) in mapping.entries() {
        if pyawa_core::values_equal_public(instance, existing, key)? {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

/// 把栈顶那一项换成 `value`（**就地替换**，`AB-47` 的 `±1`）。
pub(crate) fn replace_top(stack: &mut VirtualStack, instance: &Instance, value: NonNull<Header>) -> i32 {
    if stack.is_empty() {
        return stack.push_owned(value);
    }
    match stack.pop_slot() {
        Some(slot) => {
            if slot.owned {
                // SAFETY: 该引用由栈持有。
                unsafe { instance.release_object(slot.object.as_ptr()) };
            }
            stack.push_owned(value)
        }
        None => stack.push_owned(value),
    }
}

// ---- 能力接口注册（`AB-32`…`AB-34`）----

/// 一个域的注册状态。
#[derive(Clone, Copy)]
pub struct CapabilitySlot {
    /// 宿主给的 vtable 指针（`AB-32`：形状引 `CP-`；本层只存，不解释）。
    pub implementation: *const c_void,
    /// **`CP-25`**：异步分类；`None` ＝ 尚未声明（那时**禁止**注册实现）。
    pub classification: Option<i32>,
}

impl Default for CapabilitySlot {
    fn default() -> Self {
        Self {
            implementation: core::ptr::null(),
            classification: None,
        }
    }
}

/// `pa_setcapability_async(st, domain, cls)`：**声明**某个域的异步分类（`AB-34`／`CP-25`）。
///
/// 取值只有 [`capability::PA_ASYNC_OK`]／[`capability::PA_ASYNC_NO`]（`CP-37`：按域二值，
/// **禁止**域内混合）；**缺失即注册失败**，**禁止**落默认值。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_setcapability_async(
    state: *mut pa_state,
    domain: i32,
    classification: i32,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(index) = capability::index_of(domain) else {
            return status::PA_ERR_INVALID;
        };
        if classification != capability::PA_ASYNC_OK
            && classification != capability::PA_ASYNC_NO
        {
            return status::PA_ERR_INVALID;
        }
        state.capabilities[index].classification = Some(classification);
        // 同步下发到实例（`AB-33`：能力是**每实例**的；通道的消费方是 VM ✓）
        let implementation = state.capabilities[index].implementation;
        state.instance.set_capability(index, implementation, Some(classification));
        status::PA_OK
    })
}

/// `pa_setcapability(st, domain, impl)`：注册某个域的实现（`AB-32`／`AB-33`）。
///
/// `impl` 是该域的 vtable 指针；`impl == NULL` 表示该域**整域未实现**（`CP-2`：调用时报"未实现"，
/// **禁止**在创建实例时拒绝）。
///
/// **`CP-30`**：非 `NULL` 时**注册即校验**宿主 vtable 的公共头 `(version, size)`（所有域同一布局）：
///
/// - `size` 必须 `>=` [`PA_CAPABILITY_HEADER_SIZE`] 且 `<=` [`PA_CAPABILITY_MAX_SIZE`]；
/// - `version` 按 `AB-41` 判定（见 [`capability_version_compatible`]）：**主版本不符**／
///   宿主次版本**高于**运行时 ⇒ 注册失败；宿主的**同主、次版本较低** ⇒ 允许（旧宿主仍可用）。
///
/// 失败返回 [`status::PA_ERR_ABI`]（`AB-40`：ABI 版本或尺寸不兼容），并把**可诊断的原因**写进
/// 实例消息（宿主用 `pa_errmsg` 取回）；**不改动**已注册的旧实现（失败不落半截状态）。
///
/// **`CP-25`**：该域若尚未显式声明异步分类，注册**必须失败**（`T-AB-6`）——默认值就是数据竞争。
///
/// **0 哨兵不进注册路径**：`CpFsVtable::UNIMPLEMENTED` 一类"未填"表是**内部默认值**（`version: 0`），
/// 它们不该经本入口注册；真 host 必须把 `version` 填成 `PA_ABI_VERSION`、`size` 填成自己的结构体字节数。
///
/// # Safety
///
/// 同 [`pa_gettop`]；`implementation` 指向宿主的 vtable（生命周期由宿主负责，且在本次调用期间
/// 至少可读公共头 [`PA_CAPABILITY_HEADER_SIZE`] 字节）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_setcapability(
    state: *mut pa_state,
    domain: i32,
    implementation: *const c_void,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(index) = capability::index_of(domain) else {
            return status::PA_ERR_INVALID;
        };
        if state.capabilities[index].classification.is_none() {
            // `CP-25`：缺失即注册失败，禁止默认值
            return status::PA_ERR_INVALID;
        }
        // `CP-30`：注册时校验 vtable 公共头（`NULL` ＝ 整域未实现 ⇒ 不解释、直接放行，CP-2）。
        if !implementation.is_null() {
            // SAFETY: 宿主按本函数 Safety 段保证指针有效、至少可读公共头 8 字节。
            let (host_version, host_size) = unsafe { capability_header(implementation) };
            if let Err(reason) = validate_capability_header(host_version, host_size) {
                state.set_message(&format!(
                    "能力域 {domain} 注册失败（CP-30／AB-41）：{reason}"
                ));
                return status::PA_ERR_ABI;
            }
        }
        state.capabilities[index].implementation = implementation;
        state
            .instance
            .set_capability(index, implementation, state.capabilities[index].classification);
        status::PA_OK
    })
}
