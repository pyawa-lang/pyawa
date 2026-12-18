// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `pa_pushnumber(st, d)`：压入浮点（+1）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushnumber(state: *mut pa_state, value: f64) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let float_type = match state.instance.type_named("float") {
            Some(ty) => ty,
            None => return status::PA_ERR_RUNTIME,
        };
        let object = state
            .instance
            .alloc(FloatObject::new(float_type, value))
            .into_raw()
            .cast::<Header>();
        state.stack.push_owned(object)
    })
}

/// `pa_pushstring(st, s, len)`：压入字符串（**复制**语义；`len < 0` 时按 NUL 结尾算）。
///
/// # Safety
///
/// `s` 要么是 `NULL`（且 `len <= 0`），要么指向 `len` 字节可读（`len < 0` 时须 NUL 结尾）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushstring(
    state: *mut pa_state,
    text: *const c_char,
    len: isize,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let bytes: &[u8] = if text.is_null() {
            if len > 0 {
                return status::PA_ERR_INVALID;
            }
            &[]
        } else if len < 0 {
            // SAFETY: 调用方保证 NUL 结尾。
            unsafe { core::ffi::CStr::from_ptr(text) }.to_bytes()
        } else {
            // SAFETY: 调用方保证 len 字节可读。
            unsafe { core::slice::from_raw_parts(text.cast::<u8>(), len as usize) }
        };
        let owned = match String::from_utf8(bytes.to_vec()) {
            Ok(text) => text,
            Err(_) => return status::PA_ERR_INVALID,
        };
        let object = state.instance.new_str(&owned);
        state.stack.push_owned(object)
    })
}

/// `pa_pushbytes(st, p, len)`：压入字节串（**复制**语义；`len < 0` 时按 NUL 结尾算）。
///
/// `AB-62`：`bytes` 走**这一条**（不新增函数）——二进制不能无损穿过十进制文本。
///
/// # Safety
///
/// 同 [`pa_pushstring`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushbytes(state: *mut pa_state, bytes: *const c_char, len: isize) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let slice: &[u8] = if bytes.is_null() {
            if len > 0 {
                return status::PA_ERR_INVALID;
            }
            &[]
        } else if len < 0 {
            // SAFETY: 调用方保证 NUL 结尾。
            unsafe { core::ffi::CStr::from_ptr(bytes) }.to_bytes()
        } else {
            // SAFETY: 调用方保证 len 字节可读。
            unsafe { core::slice::from_raw_parts(bytes.cast::<u8>(), len as usize) }
        };
        let object = state.instance.new_bytes(slice);
        state.stack.push_owned(object)
    })
}

/// `pa_pushintstring(st, s, len)`：从**十进制**串构造整数并压栈（`+1`）——`AB-62`。
///
/// - 语义**就是**参照的 `int(s)`：这里**不自己解析**，而是把串交给 `int` 类型的构造槽
///   （**一处真相**：接受哪些写法、位数上限、消息都跟着那条路走）
/// - `len < 0` ⇒ 按 NUL 结尾算（与 [`pa_pushstring`] 同口径）
/// - 失败：**解析失败 ⇒ `PA_ERR_INVALID`**；**位数超上限 ⇒ `PA_ERR_RUNTIME`**（照 `AB-62`
///   的"超限 ⇒ `ValueError`"——本 ABI 里脚本异常走 `PA_ERR_RUNTIME`，消息经 `pa_errmsg` 取）
///
/// # Safety
///
/// `s` 要么是 `NULL`（且 `len <= 0`），要么指向 `len` 字节可读（`len < 0` 时须 NUL 结尾）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushintstring(
    state: *mut pa_state,
    text: *const c_char,
    len: isize,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let slice: &[u8] = if text.is_null() {
            if len > 0 {
                return status::PA_ERR_INVALID;
            }
            &[]
        } else if len < 0 {
            // SAFETY: 调用方保证 NUL 结尾。
            unsafe { core::ffi::CStr::from_ptr(text) }.to_bytes()
        } else {
            // SAFETY: 调用方保证 len 字节可读。
            unsafe { core::slice::from_raw_parts(text.cast::<u8>(), len as usize) }
        };
        let Ok(owned) = String::from_utf8(slice.to_vec()) else {
            // 非 UTF-8 不可能是 `int()` 收的十进制串
            return status::PA_ERR_INVALID;
        };
        // 位数上限的**分类**（不在这里拦——拦与消息都在 `int()` 那条路上）：
        // 超限属于 `AB-62` 的"⇒ ValueError"，其余解析失败属于 `PA_ERR_INVALID`
        let limit = state.instance.int_max_str_digits();
        let digits = owned
            .chars()
            .filter(|character| character.is_ascii_digit())
            .count();
        let over_limit = limit != 0 && digits > limit as usize;

        let Some(int_type) = state.instance.type_named("int") else {
            return status::PA_ERR_RUNTIME;
        };
        let callable = state.instance.type_value(int_type);
        let argument = state.instance.new_str(&owned);
        let outcome = pyawa_core::call_value(&state.instance, callable, &[argument], &[]);
        match outcome {
            Ok(value) => state.stack.push_owned(value),
            Err(pyawa_core::ExecError::Raised { exception }) => {
                let message = exception_message(&state.instance, exception.get());
                state.set_message(&message);
                if over_limit {
                    status::PA_ERR_RUNTIME
                } else {
                    status::PA_ERR_INVALID
                }
            }
            Err(other) => {
                state.set_message(&exec_error_text(&other));
                exec_error_status(&other)
            }
        }
    })
}


/// `pa_pushhandle(st, h)`：压入已有对象句柄（不透明，`AB-14`）——**新增一份引用**。
///
/// # Safety
///
/// `handle` 必须是本实例此前通过 ABI 取得的、仍然有效的句柄。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushhandle(state: *mut pa_state, handle: *mut c_void) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(object) = NonNull::new(handle.cast::<Header>()) else {
            return status::PA_ERR_INVALID;
        };
        // SAFETY: 调用方保证句柄有效。
        unsafe { state.instance.incref_object(object.as_ptr()) };
        state.stack.push_owned(object)
    })
}

/// `pa_toboolean(st, idx)`：真值转换（给 0／1）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_toboolean(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        match state.stack.get(index) {
            Some(slot) => i32::from(truthy(&state.instance, slot.object)),
            None => status::PA_ERR_INVALID,
        }
    })
}

/// `pa_tointeger(st, idx)`：整数转换；失败 `PA_ERR_INVALID`。
///
/// **超出 `i64` 的整数**本接口**表达不了** ⇒ 如实返 `PA_ERR_NOTIMPLEMENTED`（`AB-22`："未提供"
/// 与"用法错"分得开）。**任意精度走 `pa_tointstring`／`pa_pushintstring`（`AB-62`）**——§12.18 C6
/// 复核结论：大整数 ABI 面**无新通道缺口**，本函数只承担 i64 投影；别在这里截断。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_tointeger(state: *mut pa_state, index: i32, out: *mut i64) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if out.is_null() {
            return status::PA_ERR_INVALID;
        }
        let Some(slot) = state.stack.get(index) else {
            return status::PA_ERR_INVALID;
        };
        let value = match tag_of(&state.instance, slot.object) {
            tag::PA_TINTEGER => {
                // SAFETY: 类型身份已确认。
                let payload = unsafe { &*slot.object.as_ptr().cast::<IntObject>() }.value.clone();
                match payload.to_i64() {
                    Some(value) => value,
                    None => {
                        state.set_message(
                            "这个整数超出 i64：任意精度用 `pa_tointstring`（`AB-62`）；本函数只给 i64 投影（§12.18 C6）",
                        );
                        return status::PA_ERR_NOTIMPLEMENTED;
                    }
                }
            }
            tag::PA_TBOOLEAN => {
                // SAFETY: 同上。
                i64::from(unsafe { &*slot.object.as_ptr().cast::<pyawa_core::BoolObject>() }.value)
            }
            tag::PA_TNUMBER => {
                // SAFETY: 同上。
                unsafe { &*slot.object.as_ptr().cast::<FloatObject>() }.value as i64
            }
            _ => return status::PA_ERR_INVALID,
        };
        // SAFETY: 调用方保证 out 可写。
        unsafe { *out = value };
        status::PA_OK
    })
}

/// `pa_tonumber(st, idx)`：浮点转换；失败 `PA_ERR_INVALID`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_tonumber(state: *mut pa_state, index: i32, out: *mut f64) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if out.is_null() {
            return status::PA_ERR_INVALID;
        }
        let Some(slot) = state.stack.get(index) else {
            return status::PA_ERR_INVALID;
        };
        let value = match tag_of(&state.instance, slot.object) {
            tag::PA_TNUMBER => {
                // SAFETY: 类型身份已确认。
                unsafe { &*slot.object.as_ptr().cast::<FloatObject>() }.value
            }
            tag::PA_TINTEGER => {
                // SAFETY: 同上。大整数走 `to_f64`（正确舍入；溢出给 ±inf）
                unsafe { &*slot.object.as_ptr().cast::<IntObject>() }.value.to_bigint().to_f64()
            }
            _ => return status::PA_ERR_INVALID,
        };
        // SAFETY: 调用方保证 out 可写。
        unsafe { *out = value };
        status::PA_OK
    })
}

/// `pa_tostring(st, idx, len*)`：取只读视图（**借用**，`AB-15`／`AB-48`）。
///
/// 返回的指针在**下一次可能改写它的调用**之前有效（本实现把它放在状态的 `view` 里）。
/// 返回指针 ⇒ 走 [`boundary_ptr`]（panic 被捕获时给 `NULL`，`CX-11`）。
///
/// # Safety
///
/// `len` 可为 `NULL`；否则须可写。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_tostring(
    state: *mut pa_state,
    index: i32,
    len: *mut usize,
) -> *const c_char {
    // 闭包**写在 `unsafe` 块外**：里面的 `unsafe` 块各自明确（不靠外层继承）。
    let read_view = || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null();
        };
        if state.diagnostic {
            return core::ptr::null();
        }
        let Some(slot) = state.stack.get(index) else {
            return core::ptr::null();
        };
        if tag_of(&state.instance, slot.object) != tag::PA_TSTRING {
            return core::ptr::null();
        }
        // SAFETY: 类型身份已确认。
        let text = unsafe { &*slot.object.as_ptr().cast::<StrObject>() }
            .value()
            .to_owned();
        if !len.is_null() {
            // SAFETY: 调用方保证 len 可写。
            unsafe { *len = text.len() };
        }
        state.view = Some(text.into_bytes());
        match &state.view {
            Some(bytes) => bytes.as_ptr().cast::<c_char>(),
            None => core::ptr::null(),
        }
    };
    // SAFETY: 调用方保证 state 是 pa_create 交回且尚未销毁的指针；boundary_ptr 只用它回填消息。
    unsafe { boundary_ptr(state, read_view) }
}

/// `pa_tointstring(st, idx, len*)`：**整数**的十进制只读**借用**视图（`AB-62`；约定同
/// [`pa_tostring`]：指针在下一次可能改写它的调用之前有效，`AB-48`）。
///
/// **覆盖全部整数**（`i64` 内的也走它 ⇒ 宿主只需一条统一路径）。失败返 `NULL`：
/// **非整数**（`bool` 也算——它的 `i64` 视图走 `pa_tointeger`）与**位数超上限**（`TS-45` 的
/// `sys.get_int_max_str_digits()`）；原因写进实例消息，`pa_errmsg` 取。
///
/// 渲染走 `OM-11` 的 `str` 槽（**一处真相**：位数上限与消息都跟着 [`Instance::object_str`]）。
/// 返回指针 ⇒ 走 [`boundary_ptr`]（panic 被捕获时给 `NULL`，`CX-11`）。
///
/// # Safety
///
/// `len` 可为 `NULL`；否则须可写。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_tointstring(
    state: *mut pa_state,
    index: i32,
    len: *mut usize,
) -> *const c_char {
    // 闭包**写在 `unsafe` 块外**：里面的 `unsafe` 块各自明确（不靠外层继承）。
    let read_view = || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null();
        };
        if state.diagnostic {
            return core::ptr::null();
        }
        let Some(slot) = state.stack.get(index) else {
            return core::ptr::null();
        };
        // `bool` 是 `int` 的子类型（`TS-40`），但"整数的十进制"不含它 ⇒ 明确拒掉，
        // 不把 `True` 静默渲染成 `1`（`pa_tointeger`／`pa_toboolean` 已覆盖它）
        if state.instance.is_bool(slot.object)
            || Some(state.instance.type_of(slot.object)) != state.instance.type_named("int")
        {
            state.set_message(
                "`pa_tointstring`：这个槽位不是 `int`（`AB-62`；`bool` 走 `pa_tointeger`）",
            );
            return core::ptr::null();
        }
        match state.instance.object_str(slot.object) {
            Ok(text) => {
                if !len.is_null() {
                    // SAFETY: 调用方保证 len 可写。
                    unsafe { *len = text.len() };
                }
                state.view = Some(text.into_bytes());
                match &state.view {
                    Some(bytes) => bytes.as_ptr().cast::<c_char>(),
                    None => core::ptr::null(),
                }
            }
            Err(error) => {
                state.set_message(&exec_error_text(&error));
                core::ptr::null()
            }
        }
    };
    // SAFETY: 调用方保证 state 是 pa_create 交回且尚未销毁的指针；boundary_ptr 只用它回填消息。
    unsafe { boundary_ptr(state, read_view) }
}

/// `pa_tobytes(st, idx, len*)`：字节串的只读**借用**视图（`AB-62`；约定同 [`pa_tostring`]）。
///
/// 非 `bytes` ⇒ `NULL`。返回指针 ⇒ 走 [`boundary_ptr`]（panic 被捕获时给 `NULL`，`CX-11`）。
///
/// # Safety
///
/// 同 [`pa_tostring`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_tobytes(
    state: *mut pa_state,
    index: i32,
    len: *mut usize,
) -> *const c_char {
    // 闭包**写在 `unsafe` 块外**：里面的 `unsafe` 块各自明确（不靠外层继承）。
    let read_view = || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null();
        };
        if state.diagnostic {
            return core::ptr::null();
        }
        let Some(slot) = state.stack.get(index) else {
            return core::ptr::null();
        };
        // ABI 的 `pa_tag` 里**没有** bytes（`AB-62` 也不新增函数／tag）⇒ 用类型面判断；
        // 宿主想知道"是不是 bytes"就用本函数：非 bytes 一定给 `NULL`
        let Some(bytes) = state.instance.bytes_value(slot.object) else {
            return core::ptr::null();
        };
        let owned = bytes.to_vec();
        if !len.is_null() {
            // SAFETY: 调用方保证 len 可写。
            unsafe { *len = owned.len() };
        }
        state.view = Some(owned);
        match &state.view {
            Some(bytes) => bytes.as_ptr().cast::<c_char>(),
            None => core::ptr::null(),
        }
    };
    // SAFETY: 调用方保证 state 是 pa_create 交回且尚未销毁的指针；boundary_ptr 只用它回填消息。
    unsafe { boundary_ptr(state, read_view) }
}

/// **`AB-80`**：一次性把 `p[0..len]` 写回 `idx` 指向的 **`bytearray`** 数据区（栈契约 `—`）。
///
/// 唯一接受**恰好 `bytearray` 类型**的对象（子类也拒绝，与 core `Instance::write_bytearray_at`
/// 同口径）；`bytes`／`memoryview`／非字节类型 ⇒ `PA_ERR_INVALID`。只写数据区、不扩容/不重分配；
/// 范围用 `checked_add`（溢出/越界都拒绝，**不部分写**）；`len == 0` 且 `offset <= 当前长度`
/// ⇒ no-op `PA_OK`；失败写 `pa_errmsg`（`AB-48`）。**不借出 VM 内存**。
///
/// # Safety
///
/// `state` 按 `AB-57` 存活；`p` 在 `len > 0` 时必须可读 `len` 字节（本函数只读、不保留）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_writetobytes(
    state: *mut pa_state,
    index: i32,
    offset: usize,
    p: *const c_void,
    len: usize,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(slot) = state.stack.get(index) else {
            state.set_message("`AB-80`：`idx` 越界");
            return status::PA_ERR_INVALID;
        };
        // **恰好 `bytearray`**（子类拒绝；`bytes` 不可写）。
        let bytearray = state.instance.type_named("bytearray").expect("bytearray 已登记");
        if state.instance.type_of(slot.object) != bytearray {
            let type_name = state.instance.type_name(state.instance.type_of(slot.object)).to_owned();
            state.set_message(&format!(
                "`AB-80`：只接受恰好 `bytearray`（当前是 `{type_name}`；`bytes`/子类/非字节均拒绝）"
            ));
            return status::PA_ERR_INVALID;
        }
        if p.is_null() && len > 0 {
            state.set_message("`AB-80`：`p == NULL` 且 `len > 0`");
            return status::PA_ERR_INVALID;
        }
        let Some(end) = offset.checked_add(len) else {
            state.set_message("`AB-80`：`offset + len` 溢出 usize");
            return status::PA_ERR_INVALID;
        };
        // 当前长度（只用于范围校验；写回仍走 core 的同一把尺）。
        let Some(current) = state.instance.bytes_like_value(slot.object) else {
            state.set_message("`AB-80`：目标不是可写字节对象");
            return status::PA_ERR_INVALID;
        };
        if end > current.len() {
            state.set_message(&format!(
                "`AB-80`：写入范围越界（offset {offset} + len {len} > 长度 {}）",
                current.len()
            ));
            return status::PA_ERR_INVALID;
        }
        let bytes: &[u8] = if len == 0 {
            &[]
        } else {
            // SAFETY: 调用方按 Safety 段保证 p 在 len>0 时可读 len 字节。
            unsafe { core::slice::from_raw_parts(p.cast::<u8>(), len) }
        };
        if !state.instance.write_bytearray_at(slot.object, offset, bytes) {
            state.set_message("`AB-80`：写回失败（目标不是恰好 bytearray 或范围不符）");
            return status::PA_ERR_INVALID;
        }
        status::PA_OK
    })
}

/// `pa_newtable(st)`：新建表（本层就是 `dict`）（+1）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_newtable(state: *mut pa_state) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let dict_type = match state.instance.type_named("dict") {
            Some(ty) => ty,
            None => return status::PA_ERR_RUNTIME,
        };
        let object = state
            .instance
            .alloc(DictObject::new(dict_type, core::cell::RefCell::new(Vec::new())))
            .into_raw()
            .cast::<Header>();
        state.stack.push_owned(object)
    })
}

/// `pa_newlist(st, n)`：新建长度 `n` 的列表（元素为 `None`）（+1）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_newlist(state: *mut pa_state, length: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if length < 0 {
            return status::PA_ERR_INVALID;
        }
        let list_type = match state.instance.type_named("list") {
            Some(ty) => ty,
            None => return status::PA_ERR_RUNTIME,
        };
        let nil = state.instance.singletons().none();
        let mut items: Vec<NonNull<Header>> = Vec::with_capacity(length as usize);
        for _ in 0..length {
            // SAFETY: 单例由实例持有；列表要自己那份。
            unsafe { state.instance.incref_object(nil.as_ptr()) };
            items.push(nil);
        }
        let object = state
            .instance
            .alloc(ListObject::new(list_type, core::cell::RefCell::new(items)))
            .into_raw()
            .cast::<Header>();
        state.stack.push_owned(object)
    })
}

/// **`AB-70`**：`pa_tohandle(st, idx, void **payload_out)`（栈契约 `—`）。
///
/// 栈上 `idx` 指向**宿主对象**（`pa_newtype` 注册的类型或其 Python 子类）⇒ `PA_OK`，
/// `*payload_out` 指向 **VM 分配**的载荷（`AB-58`；`payload_size == 0` ⇒ `NULL`）。
/// **只借出、不转移**（`AB-15`／`AB-17`）：指针在下一次可能触发释放的调用前有效；
/// 宿主**禁止** `free`／`realloc`。
///
/// 失败面：`idx` 越界／`payload_out == NULL`／**栈上不是宿主对象** ⇒ `PA_ERR_INVALID`。
/// **判定"是不是我的句柄"不要用 `pa_type == PA_THANDLE`**：`list`／普通实例也报
/// `PA_THANDLE`（`AB-63`）——这里按"类型是不是宿主布局"如实报错（`AB-22`）。
///
/// # Safety
///
/// 同 [`pa_gettop`]；`payload_out` 必须可写（不可为 `NULL`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_tohandle(
    state: *mut pa_state,
    index: i32,
    payload_out: *mut *mut core::ffi::c_void,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if payload_out.is_null() {
            state.set_message("pa_tohandle：payload_out 不能为 NULL");
            return status::PA_ERR_INVALID;
        }
        let Some(object) = state.stack.get(index).map(|slot| slot.object) else {
            state.set_message("pa_tohandle：栈索引越界");
            return status::PA_ERR_INVALID;
        };
        // SAFETY: 栈槽持有一份引用 ⇒ object 存活；类型对象由注册表持有。
        let type_object = unsafe { object.as_ref() }.ty();
        // SAFETY: 同上。
        let layout = unsafe { type_object.as_ref() };
        if !layout.is_host_layout() {
            state.set_message("pa_tohandle：栈上那一项不是宿主对象句柄（AB-70）");
            return status::PA_ERR_INVALID;
        }
        let payload_size = layout.instance_size().saturating_sub(layout.payload_offset());
        let payload = if payload_size == 0 {
            core::ptr::null_mut()
        } else {
            // SAFETY: 载荷紧跟头部、由 VM 分配（`AB-58`）；本函数只借出指针，不转移所有权。
            unsafe {
                object
                    .as_ptr()
                    .cast::<u8>()
                    .add(layout.payload_offset())
                    .cast::<core::ffi::c_void>()
            }
        };
        // SAFETY: 调用方保证 `payload_out` 可写（上面判过非 NULL）。
        unsafe { *payload_out = payload };
        status::PA_OK
    })
}

/// `pa_retain(st, idx)`：借用 → 持有（`AB-15`）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_retain(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(slot) = state.stack.get(index) else {
            return status::PA_ERR_INVALID;
        };
        if slot.owned {
            return status::PA_OK;
        }
        // SAFETY: 该槽位借用着一份存活引用。
        unsafe { state.instance.incref_object(slot.object.as_ptr()) };
        let _ = state.stack.mark_owned(index);
        status::PA_OK
    })
}

/// `pa_release(st, idx)`：持有 → 释放（`AB-15`）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_release(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(was_owned) = state.stack.mark_borrowed(index) else {
            return status::PA_ERR_INVALID;
        };
        if was_owned {
            let Some(slot) = state.stack.get(index) else {
                return status::PA_ERR_INVALID;
            };
            // SAFETY: 该引用由栈持有，刚转成借用 ⇒ 这里归还。
            unsafe { state.instance.release_object(slot.object.as_ptr()) };
        }
        status::PA_OK
    })
}

// ---- 全局变量（`pa_getglobal`／`pa_setglobal`）----

/// `pa_getglobal(st, name)`：读模块全局（+1）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针；`name` 是 NUL 结尾的 UTF-8。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_getglobal(state: *mut pa_state, name: *const c_char) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        // SAFETY: globals 由本状态持有，存活。
        let mapping = unsafe { &*state.globals.as_ptr().cast::<DictObject>() };
        let position = mapping
            .find_live_position(|key| str_equals(&state.instance, key, &text));
        match position {
            Some(position) => {
                let (_, value) = mapping.entry(position).expect("刚查到的位置");
                // SAFETY: 值由字典持有；栈要自己那份。
                unsafe { state.instance.incref_object(value.as_ptr()) };
                state.stack.push_owned(value)
            }
            None => {
                // **§12.13 #3**：缺失名 ⇒ `PA_ERR_INVALID`（**不压栈**）；原"压 nil"作废。
                state.set_message(&format!("`AB-15`：全局名 `{text}` 不存在"));
                status::PA_ERR_INVALID
            }
        }
    })
}

/// `pa_setglobal(st, name)`：写模块全局（−1）。
///
/// # Safety
///
/// 同 [`pa_getglobal`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_setglobal(state: *mut pa_state, name: *const c_char) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        let Some(slot) = state.stack.pop_slot() else {
            return status::PA_ERR_INVALID;
        };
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
        // 栈交出那份引用（若槽位是借用，则补一份）
        if !slot.owned {
            // SAFETY: 借用着一份存活引用。
            unsafe { state.instance.incref_object(slot.object.as_ptr()) };
        }
        let key = state.instance.new_str(&text);
        mapping.insert_raw(key, slot.object);
        status::PA_OK
    })
}

// ---- 调用（`pa_call`／`pa_pcall`）与错误（`pa_error`）----

/// `pa_call(st, nargs, nresults)`：调用（−nargs+nresults）。
///
/// 栈上是 `[…, 可调用, 实参…]`；成功后结果替换掉它们（净 `−nargs−1+nresults`）。
/// 异常经状态码 ＋ `pa_errmsg`。
///
/// **`AB-72`**：`nresults` 是**精确**结果数——`0` ⇒ 丢弃结果；`≥1` ⇒ 产出 `nresults` 项
/// （v1 的调用固定产出 1 个结果，其余补 `None`；未来多值通道按"多截、少补 `None`"）。
///
/// 本入口自己走 [`boundary`]（`CX-11`）——公共实现 [`call_inner`] **不含** `catch_unwind`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_call(state: *mut pa_state, nargs: i32, nresults: i32) -> i32 {
    boundary(|| unsafe { call_inner(state, nargs, nresults, false) })
}

/// `pa_pcall(st, nargs, nresults)`：受保护调用（语义同 `pa_call`，显式区分调用点）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pcall(state: *mut pa_state, nargs: i32, nresults: i32) -> i32 {
    boundary(|| unsafe { call_inner(state, nargs, nresults, true) })
}

/// `pa_resume(st, nargs, nresults)`：恢复生成器/协程（`AB-84`，`PA_ABI_MINOR` 15）。
///
/// 栈：`[..., coroutine, arg?]`；`nargs` 只接受 `0`（send `None`）或 `1`（send 值）；
/// `nresults` 必须为 `1`。成功返回 `PA_YIELDED` 或 `PA_COMPLETED`；脚本异常 ⇒ `PA_ERR_RUNTIME`；
/// 中断 ⇒ `PA_ERR_INTERRUPT`；非生成器/协程或已完成的协程 ⇒ `PA_ERR_INVALID`（不改栈）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_resume(state: *mut pa_state, nargs: i32, nresults: i32) -> i32 {
    boundary(|| unsafe { resume_inner(state, nargs, nresults, false) })
}

/// `pa_throw(st, nargs, nresults)`：把异常送回生成器/协程（`AB-85`，`PA_ABI_MINOR` 15）。
///
/// 栈：`[..., coroutine, exception]`；`nargs` 必须为 `1`；其余同 [`pa_resume`]。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_throw(state: *mut pa_state, nargs: i32, nresults: i32) -> i32 {
    boundary(|| unsafe { resume_inner(state, nargs, nresults, true) })
}

/// 判断对象是否是**已跑完**的生成器/协程（只读类型身份＋生成器载荷）。
pub(crate) fn generator_finished(instance: &Instance, object: NonNull<Header>) -> bool {
    let name = instance.type_name(instance.type_of(object));
    if name != "generator" && name != "coroutine" {
        return false;
    }
    // SAFETY: 类型身份已确认；coroutine/generator 共用这一载荷（见 `builtin/generator.rs`）。
    unsafe { (&*object.as_ptr().cast::<pyawa_core::GeneratorObject>()).finished() }
}

pub(crate) fn generator_started(instance: &Instance, object: NonNull<Header>) -> bool {
    let name = instance.type_name(instance.type_of(object));
    if name != "generator" && name != "coroutine" {
        return false;
    }
    // SAFETY: 类型身份已确认。
    unsafe { (&*object.as_ptr().cast::<pyawa_core::GeneratorObject>()).started() }
}

