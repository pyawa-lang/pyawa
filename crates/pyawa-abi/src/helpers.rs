// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 辅助层 `paL_`（`§15.4`，18 个）：**不引入核心层没有的语义**（`AB-4`／`AB-6`）。
//!
//! §15.4 只给名字与语义、**没有给签名**；本层按 `AB-19`（跨边界函数必须返回状态码）统一取
//! "**状态码 ＋ 出参**"形态，签名写在 `include/pa.h` 里（那处就是唯一定义处）。
//!
//! 接线状态（§12.18 C 组）：
//! - `paL_dostring`／`paL_dofile`：已接（走 `pa_exec_string`／`pa_exec_file` ＋ `paL_execresult`；
//!   `int mode`：0＝python、1＝pyawa）；
//! - `paL_where`：`code:line` 视图（当前帧／`f_back` 链；数据面 `OM-42`、链语义 `BC-60`）；
//! - `paL_requiref`：已接（`sys.modules` → 宿主 `openf` → `import_through_bridge`）；
//! - `paL_errorf`：C 头 `static inline`（宿主侧 `vsnprintf`，不新增导出符号）；
//! - `paL_openlibs` **由组合根（`pyawa-runtime`）提供**（§12.13 #1；本 crate 不再导出它）。
//!
//! **`CX-11`**：本层每个 `paL_` 导出入口都自己走 [`crate::boundary`]——panic 绝不跨 FFI 边界。

use core::ffi::{c_char, c_void};
use core::ptr::NonNull;

use pyawa_core::{DictObject, Header, Instance, ListObject, StrObject, TupleObject};

use crate::status::*;
use crate::{boundary, pa_state, stack};

/// 批量注册表项（`paL_setfuncs` 用；`AB-25` 要求每个函数都带签名，故这里也带）。
#[repr(C)]
pub struct pa_reg {
    /// 函数名（NUL 结尾的 UTF-8）。
    pub name: *const c_char,
    /// 宿主函数。
    pub function: crate::host::PaHostFn,
    /// 签名（`AB-25`：**必须**给）。
    pub sig: *const crate::host::pa_sig,
}

/// 把一个已存在的值放进状态（给辅助层内部用）。
pub(crate) fn state_of<'a>(state: *mut pa_state) -> Option<&'a mut pa_state> {
    // SAFETY: 调用方保证 state 是 `pa_create` 交回且尚未销毁的指针。
    unsafe { state.as_mut() }
}

/// 给状态写一条错误信息（`pa_errmsg` 会取回它）。
pub(crate) fn set_message(state: &mut pa_state, message: &str) {
    state.set_message(message);
}

/// 长度（`paL_len`）：字符串按**字节数**（`TS-22`：长度按码点，等的实现落地后再对齐），
/// 表按条目数。
fn length_of(instance: &Instance, object: NonNull<Header>) -> Option<usize> {
    // SAFETY: 调用方保证 object 存活。
    let ty = unsafe { object.as_ref() }.ty();
    if ty == instance.singletons().str_type() {
        // SAFETY: 类型身份已确认。
        return Some(unsafe { &*object.as_ptr().cast::<StrObject>() }.value().len());
    }
    if Some(ty) == instance.type_named("dict") {
        // SAFETY: 同上。
        return Some(unsafe { &*object.as_ptr().cast::<DictObject>() }.entries().len());
    }
    if Some(ty) == instance.type_named("list") {
        // SAFETY: 同上。
        return Some(unsafe { &*object.as_ptr().cast::<ListObject>() }.len());
    }
    if Some(ty) == instance.type_named("tuple") {
        // SAFETY: 同上。
        return Some(unsafe { &*object.as_ptr().cast::<TupleObject>() }.len());
    }
    if Some(ty) == instance.type_named("set") {
        // SAFETY: 同上。
        return Some(unsafe { &*object.as_ptr().cast::<DictObject>() }.entries().len());
    }
    None
}

/// `paL_checkinteger(st, idx, out)`：必须是整数，否则**抛错**（`TypeError` 语义）。
///
/// # Safety
///
/// 同 `pa_gettop`；`out` 必须可写。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_checkinteger(
    state: *mut pa_state,
    index: i32,
    out: *mut i64,
) -> i32 {
    boundary(|| {
        let status = unsafe { crate::pa_tointeger(state, index, out) };
        if status == PA_OK {
            return PA_OK;
        }
        if let Some(state) = state_of(state) {
            set_message(state, "整数参数检查失败（类型不符）");
        }
        PA_ERR_RUNTIME
    })
}

/// `paL_optinteger(st, idx, def, out)`：缺省（`nil`）时用 `def`。
///
/// # Safety
///
/// 同 [`paL_checkinteger`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_optinteger(
    state: *mut pa_state,
    index: i32,
    default: i64,
    out: *mut i64,
) -> i32 {
    boundary(|| {
        let Some(state_ref) = state_of(state) else {
            return PA_ERR_INVALID;
        };
        let absent = matches!(state_ref.stack.get(index), Some(slot) if stack::tag_of(&state_ref.instance, slot.object) == stack::tag::PA_TNIL);
        if absent {
            if out.is_null() {
                return PA_ERR_INVALID;
            }
            // SAFETY: 调用方保证 out 可写。
            unsafe { *out = default };
            return PA_OK;
        }
        unsafe { paL_checkinteger(state, index, out) }
    })
}

/// `paL_checkstring(st, idx, out, len)`：必须是字符串，否则抛错。返回**只读视图**（借用）。
///
/// # Safety
///
/// 同 `pa_tostring`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_checkstring(
    state: *mut pa_state,
    index: i32,
    out: *mut *const c_char,
    len: *mut usize,
) -> i32 {
    boundary(|| {
        if out.is_null() {
            return PA_ERR_INVALID;
        }
        let view = unsafe { crate::pa_tostring(state, index, len) };
        if view.is_null() {
            if let Some(state) = state_of(state) {
                set_message(state, "字符串参数检查失败（类型不符）");
            }
            return PA_ERR_RUNTIME;
        }
        // SAFETY: 调用方保证 out 可写。
        unsafe { *out = view };
        PA_OK
    })
}

/// `paL_optstring(st, idx, def, out, len)`：缺省时用 `def`（NUL 结尾；`NULL` 表示空串）。
///
/// # Safety
///
/// 同 [`paL_checkstring`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_optstring(
    state: *mut pa_state,
    index: i32,
    default: *const c_char,
    out: *mut *const c_char,
    len: *mut usize,
) -> i32 {
    boundary(|| {
        let Some(state_ref) = state_of(state) else {
            return PA_ERR_INVALID;
        };
        let absent = matches!(state_ref.stack.get(index), Some(slot) if stack::tag_of(&state_ref.instance, slot.object) == stack::tag::PA_TNIL);
        if absent {
            if out.is_null() {
                return PA_ERR_INVALID;
            }
            // SAFETY: 调用方保证 out／len 可写。
            unsafe {
                *out = default;
                if !len.is_null() {
                    *len = if default.is_null() {
                        0
                    } else {
                        core::ffi::CStr::from_ptr(default).to_bytes().len()
                    };
                }
            }
            return PA_OK;
        }
        unsafe { paL_checkstring(state, index, out, len) }
    })
}

/// `paL_len(st, idx, out)`：长度（字符串按字节、表/列表/元组/集合按项数）。
///
/// # Safety
///
/// 同 [`paL_checkinteger`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_len(state: *mut pa_state, index: i32, out: *mut usize) -> i32 {
    boundary(|| {
        let Some(state_ref) = state_of(state) else {
            return PA_ERR_INVALID;
        };
        if out.is_null() {
            return PA_ERR_INVALID;
        }
        let Some(slot) = state_ref.stack.get(index) else {
            return PA_ERR_INVALID;
        };
        match length_of(&state_ref.instance, slot.object) {
            Some(length) => {
                // SAFETY: 调用方保证 out 可写。
                unsafe { *out = length };
                PA_OK
            }
            None => {
                set_message(state_ref, "取长度的对象既不是字符串也不是容器");
                PA_ERR_RUNTIME
            }
        }
    })
}

/// `paL_getsubtable(st, idx, name)`：取或建一个子表（+1）。
///
/// # Safety
///
/// 同 [`paL_checkinteger`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_getsubtable(
    state: *mut pa_state,
    index: i32,
    name: *const c_char,
) -> i32 {
    boundary(|| {
        let Some(state_ref) = state_of(state) else {
            return PA_ERR_INVALID;
        };
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { crate::host::read_c_string(name, 4096) }) else {
            return PA_ERR_INVALID;
        };
        let Some(container) = state_ref.stack.get(index).map(|slot| slot.object) else {
            return PA_ERR_INVALID;
        };
        // 自己造一份键并**持有到本次调用结束**（`subscript_read`／`subscript_write` 都只借用它）
        let key = state_ref.instance.new_str(&text);
        let outcome = match pyawa_core::subscript_read(&state_ref.instance, container, key) {
            Ok(value) => {
                // 已经有子表：直接用；不是表就覆盖掉
                // SAFETY: value 是新引用，存活。
                let is_table = Some(unsafe { value.as_ref() }.ty()) == state_ref.instance.type_named("dict");
                if is_table {
                    // SAFETY: 键那份引用由本函数持有，归还。
                    unsafe { state_ref.instance.release_object(key.as_ptr()) };
                    return state_ref.stack.push_owned(value);
                }
                // SAFETY: 不是表 ⇒ 归还这个值，改建一张表。
                unsafe { state_ref.instance.release_object(value.as_ptr()) };
                build_subtable(state_ref, container, key)
            }
            Err(_) => build_subtable(state_ref, container, key),
        };
        // SAFETY: 键那份引用由本函数持有，归还。
        unsafe { state_ref.instance.release_object(key.as_ptr()) };
        outcome
    })
}

/// 建一个空表并写进容器（`paL_getsubtable` 的后半段）。
///
/// **`key` 是借用**（`subscript_write` 的契约）——归还由调用方负责。
fn build_subtable(state: &mut pa_state, container: NonNull<Header>, key: NonNull<Header>) -> i32 {
    let dict_type = match state.instance.type_named("dict") {
        Some(ty) => ty,
        None => return PA_ERR_RUNTIME,
    };
    let table = state
        .instance
        .alloc(DictObject::new(dict_type, core::cell::RefCell::new(Vec::new())))
        .into_raw()
        .cast::<Header>();
    // 容器要一份（`subscript_write` 接管值），栈也要一份
    // SAFETY: table 存活。
    unsafe { state.instance.incref_object(table.as_ptr()) };
    if pyawa_core::subscript_write(&state.instance, container, key, table).is_err() {
        // SAFETY: 写失败：把容器那份归还。
        unsafe { state.instance.release_object(table.as_ptr()) };
        return PA_ERR_RUNTIME;
    }
    state.stack.push_owned(table)
}

/// `paL_ref(st, idx, out)`：把栈项存入**注册表**，返回整数键（`AB-15`：转为持有）。
///
/// # Safety
///
/// 同 [`paL_checkinteger`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_ref(state: *mut pa_state, index: i32, out: *mut i32) -> i32 {
    boundary(|| {
        let Some(state_ref) = state_of(state) else {
            return PA_ERR_INVALID;
        };
        let Some(slot) = state_ref.stack.get(index) else {
            return PA_ERR_INVALID;
        };
        // 注册表持有一份（`AB-15` 的借用 → 持有）
        // SAFETY: 槽位借用着存活引用。
        unsafe { state_ref.instance.incref_object(slot.object.as_ptr()) };
        state_ref.registry.push(Some(slot.object));
        let reference = state_ref.registry.len() as i32;
        if !out.is_null() {
            // SAFETY: 调用方保证 out 可写。
            unsafe { *out = reference };
        }
        PA_OK
    })
}

/// **`AB-73`**：`paL_getref(st, ref)` —— 把注册表里的值**压栈**（`+1`，新引用）。
///
/// 供宿主"属性回调返回已保存的可调用值"（例如方法函数）用：注册阶段 `paL_ref` 保存，
/// 回调里 `paL_getref` 压回。非法键 ⇒ `PA_ERR_INVALID`。
///
/// # Safety
///
/// 同 [`paL_checkinteger`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_getref(state: *mut pa_state, reference: i32) -> i32 {
    boundary(|| {
        let Some(state_ref) = state_of(state) else {
            return PA_ERR_INVALID;
        };
        if reference < 1 || reference as usize > state_ref.registry.len() {
            return PA_ERR_INVALID;
        }
        let Some(object) = state_ref.registry[reference as usize - 1] else {
            return PA_ERR_INVALID;
        };
        // 借用 → 持有（`AB-15`）：压栈交 VM 一份引用。
        // SAFETY: 注册表持有这份引用。
        unsafe { state_ref.instance.incref_object(object.as_ptr()) };
        state_ref.stack.push_owned(object)
    })
}

/// `paL_unref(st, ref)`：释放注册表里的键（**1 起**；与 `paL_ref` 的返回值对应）。
///
/// # Safety
///
/// 同 [`paL_checkinteger`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_unref(state: *mut pa_state, reference: i32) -> i32 {
    boundary(|| {
        let Some(state_ref) = state_of(state) else {
            return PA_ERR_INVALID;
        };
        if reference < 1 || reference as usize > state_ref.registry.len() {
            return PA_ERR_INVALID;
        }
        let slot = &mut state_ref.registry[reference as usize - 1];
        match slot.take() {
            Some(object) => {
                // SAFETY: 注册表持有这份引用。
                unsafe { state_ref.instance.release_object(object.as_ptr()) };
                PA_OK
            }
            // 幂等：空槽再释放什么也不做（**不是**去 decref 单例）
            None => PA_OK,
        }
    })
}

/// `paL_traceback(st, msg)`：附加上下文信息。
///
/// 只把信息并入 `pa_errmsg`；**不修改** `__traceback__`（traceback 数据面见 `OM-42`、链语义
/// 见 `BC-60`）。
///
/// # Safety
///
/// 同 [`paL_checkinteger`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_traceback(state: *mut pa_state, msg: *const c_char) -> i32 {
    boundary(|| {
        let Some(state_ref) = state_of(state) else {
            return PA_ERR_INVALID;
        };
        // SAFETY: 调用方保证 msg 是 NUL 结尾或 NULL。
        let text = unsafe { crate::host::read_c_string(msg, 4096) }
            .unwrap_or_else(|| "（无附加信息）".to_owned());
        let merged = match state_ref.message_text() {
            Some(existing) => format!("{existing}\n{text}"),
            None => text,
        };
        set_message(state_ref, &merged);
        PA_OK
    })
}

/// `paL_where(st, level, out, len)`：**当前帧（或沿 `f_back` 第 `level` 层）的 `code:line` 串**。
///
/// - `level < 0`／`out == NULL` ⇒ `PA_ERR_INVALID`；
/// - 无帧／无 code／链不足 `level` 层 ⇒ `PA_ERR_NOTIMPLEMENTED`（如实，不编造位置）；
/// - 行号无法定位 ⇒ 行号 `0`（与 `OM-42` 的 `tb_lineno` 同口径）；
/// - 出参是**借用视图**（下次调用前有效，`AB-15`）；`len` 可为 `NULL`。
/// - traceback 数据面见 `OM-42`、链语义见 `BC-60`／`T-BC-22`。
///
/// # Safety
///
/// 同 [`paL_checkinteger`]；`out` 可写，`len` 可为 `NULL`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_where(
    state: *mut pa_state,
    level: i32,
    out: *mut *const c_char,
    len: *mut usize,
) -> i32 {
    boundary(|| {
        let Some(state_ref) = state_of(state) else {
            return PA_ERR_INVALID;
        };
        if out.is_null() || level < 0 {
            return PA_ERR_INVALID;
        }
        let Some(mut frame) = state_ref.instance.current_frame() else {
            set_message(state_ref, "paL_where：当前没有 Python 帧（不在执行期）");
            return PA_ERR_NOTIMPLEMENTED;
        };
        for _ in 0..level {
            // SAFETY: frame 是本实例存活帧。
            let current = unsafe { &*frame.as_ptr().cast::<pyawa_core::Frame>() };
            let Some(previous) = current.f_back() else {
                set_message(state_ref, "paL_where：调用链不足 level 层");
                return PA_ERR_NOTIMPLEMENTED;
            };
            frame = previous;
        }
        // SAFETY: frame 是当前帧（存活对象）。
        let current = unsafe { &*frame.as_ptr().cast::<pyawa_core::Frame>() };
        let Some(code_ptr) = current.code() else {
            set_message(state_ref, "paL_where：当前帧没有 code");
            return PA_ERR_NOTIMPLEMENTED;
        };
        // SAFETY: code_ptr 是当前帧持有的 code 对象。
        let code = unsafe { &*code_ptr.as_ptr().cast::<pyawa_core::CodeObject>() };
        let name = code.name();
        // SAFETY: line_at 只读 code + 指令偏移。
        let line = pyawa_core::line_at(code, current.instruction_pointer()).unwrap_or(0);
        let text = format!("{name}:{line}");
        state_ref.view = Some(text.into_bytes());
        let Some(bytes) = &state_ref.view else {
            return PA_ERR_RUNTIME;
        };
        if !len.is_null() {
            // SAFETY: 调用方保证 len 可写。
            unsafe { *len = bytes.len() };
        }
        // SAFETY: 借用视图在下次调用前有效；out 可写。
        unsafe { *out = bytes.as_ptr().cast::<c_char>() };
        PA_OK
    })
}


/// `paL_error(st, msg)`：抛错（信息进 `pa_errmsg`）。
///
/// **形态说明**：C 变参格式化在稳定版 Rust 里做不到（要 `vsnprintf`），故这里只收**拼好的**
/// 消息；`format` 那一路等 `AB-44` 的版本策略裁定后再定（见 `README.md`）。
///
/// # Safety
///
/// 同 [`paL_checkinteger`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_error(state: *mut pa_state, msg: *const c_char) -> i32 {
    boundary(|| {
        let Some(state_ref) = state_of(state) else {
            return PA_ERR_INVALID;
        };
        // SAFETY: 调用方保证 msg 是 NUL 结尾或 NULL。
        let text = unsafe { crate::host::read_c_string(msg, 4096) }
            .unwrap_or_else(|| "宿主报告错误".to_owned());
        set_message(state_ref, &text);
        PA_ERR_RUNTIME
    })
}

/// `paL_execresult(st, status)`：状态码 → 统一收尾。
///
/// 约定（本层定，写在 `pa.h`）：`PA_OK` 压入 `True`（+1）；其余把状态码原样返回并把
/// `pa_errmsg` 留给宿主读。
///
/// # Safety
///
/// 同 [`paL_checkinteger`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_execresult(state: *mut pa_state, status: i32) -> i32 {
    boundary(|| {
        if status != PA_OK {
            return status;
        }
        let Some(state_ref) = state_of(state) else {
            return PA_ERR_INVALID;
        };
        let flag = state_ref.instance.singletons().boolean(true);
        // SAFETY: 单例由实例持有；栈要自己那份。
        unsafe { state_ref.instance.incref_object(flag.as_ptr()) };
        state_ref.stack.push_owned(flag)
    })
}

/// `paL_requiref(st, name, openf, glb)`：取或加载模块——**要模块系统**（`IM-`）⇒ 未提供。
///
/// # Safety
///
/// `paL_requiref(st, name, openf, glb)`：**取或加载模块**。
///
/// - `sys.modules` 已有 ⇒ 压模块（+1）；`glb != 0` 时同时写全局同名；
/// - 否则：`openf != NULL` ⇒ 调宿主 open 函数（`int (*)(pa_state*)`，须压入恰好一个模块值）；
///   `openf == NULL` ⇒ 经 `pyawa_core::executor::import_through_bridge` 走 `sys.path` 模块加载；
/// - 拿到模块后登记进 `sys.modules`（与导入系统同一份 dict），`glb != 0` 写全局，最后压栈（+1）。
/// - 加载失败 ⇒ `PA_ERR_RUNTIME`＋消息；`sys.modules` 缺失 ⇒ `PA_ERR_NOTIMPLEMENTED`。
///
/// # Safety
///
/// 同 [`paL_checkinteger`]；`name` NUL 结尾；`openf` 非 NULL 时必须是
/// `int (*)(pa_state *)` 形态且返回 `PA_OK` 时压入恰好一个值。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_requiref(
    state: *mut pa_state,
    name: *const c_char,
    openf: *const c_void,
    glb: i32,
) -> i32 {
    boundary(|| {
        let Some(state_ref) = state_of(state) else {
            return PA_ERR_INVALID;
        };
        // SAFETY: 调用方保证 name NUL 结尾。
        let Some(name_text) = (unsafe { crate::host::read_c_string(name, 4096) }) else {
            return PA_ERR_INVALID;
        };
        let Some(modules) = state_ref.instance.modules() else {
            set_message(state_ref, "paL_requiref：本实例没有模块表（未装 stdlib／模块系统）");
            return PA_ERR_NOTIMPLEMENTED;
        };
        if let Some(module) = state_ref.instance.dict_get(modules, &name_text) {
            // SAFETY: module 由模块表持有；栈要自己那份。
            unsafe { state_ref.instance.incref_object(module.as_ptr()) };
            if glb != 0 {
                crate::set_global_value(state_ref, &name_text, module);
            }
            return state_ref.stack.push_owned(module);
        }
        // ① 宿主 open 函数（须压入恰好一个模块值）。
        if !openf.is_null() {
            // SAFETY: 调用方按 Safety 段保证 openf 是 `int (*)(pa_state*)`。
            let open: unsafe extern "C" fn(*mut pa_state) -> i32 = unsafe {
                core::mem::transmute(openf)
            };
            let before = state_ref.stack.len();
            // SAFETY: 同上。
            let code = unsafe { open(state) };
            if code != PA_OK {
                return code;
            }
            if state_ref.stack.len() != before + 1 {
                set_message(state_ref, "paL_requiref：openf 返回 PA_OK 但没有压入恰好一个值");
                return PA_ERR_RUNTIME;
            }
            let Some(slot) = state_ref.stack.pop_slot() else {
                return PA_ERR_RUNTIME;
            };
            let module = slot.object;
            if !slot.owned {
                // SAFETY: 借用槽位；登记与压栈各要一份 ⇒ 先补一份自己持有。
                unsafe { state_ref.instance.incref_object(module.as_ptr()) };
            }
            state_ref.instance.dict_set(modules, &name_text, module);
            if glb != 0 {
                crate::set_global_value(state_ref, &name_text, module);
            }
            return state_ref.stack.push_owned(module);
        }
        // ② 走模块系统的 import（`sys.path`），与 `import` 同一条加载路径。
        match pyawa_core::executor::import_through_bridge(&state_ref.instance, &name_text) {
            Ok(Some(module)) => {
                // SAFETY: 模块由实例持有；栈要自己那份。
                unsafe { state_ref.instance.incref_object(module.as_ptr()) };
                if glb != 0 {
                    crate::set_global_value(state_ref, &name_text, module);
                }
                state_ref.stack.push_owned(module)
            }
            Ok(None) => {
                set_message(
                    state_ref,
                    &format!("paL_requiref：找不到模块 `{name_text}`（`sys.path` 无匹配）"),
                );
                PA_ERR_RUNTIME
            }
            Err(_) => {
                set_message(
                    state_ref,
                    &format!("paL_requiref：加载模块 `{name_text}` 失败"),
                );
                PA_ERR_RUNTIME
            }
        }
    })
}


/// `paL_setfuncs(st, regs, n)`：批量注册（`n < 0` 表示以 `name == NULL` 结尾）。
///
/// # Safety
///
/// `regs` 指向 `n`（或 NUL 结尾）个 [`pa_reg`]；每项的名字与签名有效。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_setfuncs(
    state: *mut pa_state,
    regs: *const pa_reg,
    count: i32,
) -> i32 {
    boundary(|| {
        if regs.is_null() {
            return PA_ERR_INVALID;
        }
        let limit = if count < 0 { i32::MAX } else { count };
        let mut index = 0i32;
        while index < limit {
            // SAFETY: 调用方保证 regs 至少有 index+1 项（或以 NULL 结尾）。
            let entry = unsafe { &*regs.add(index as usize) };
            if entry.name.is_null() {
                break;
            }
            // SAFETY: 契约同 `pa_register`。
            let status = unsafe { crate::pa_register(state, entry.name, entry.function, entry.sig) };
            if status != PA_OK {
                return status;
            }
            index += 1;
        }
        PA_OK
    })
}

/// `paL_dostring(st, s, mode)`：执行字符串——**本层现在卡在别处**：`§15.4` 只给名字与语义、
/// 没给签名，`pa.h` 里这个 `int mode` 的**取值域也没人写过**（编译器已经有了：核心层
/// `pa_exec_string` 已落地，`AB-60` 管的是它的**字符串** `mode`）⇒ 替这里发明一个 int 编码
/// 是替尚未写出的规格做决定，故仍如实报"未提供"。
///
/// # Safety
///
/// `paL_dostring(st, s, mode)`：执行字符串并统一收尾（`int mode`：`0`＝`"python"`、
/// `1`＝`"pyawa"`；其它 ⇒ `PA_ERR_INVALID`）。成功时按 `paL_execresult` 压 `True`（+1）。
///
/// # Safety
///
/// 同 [`paL_checkinteger`]；`s` NUL 结尾。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_dostring(
    state: *mut pa_state,
    source: *const c_char,
    mode: i32,
) -> i32 {
    boundary(|| {
        let Some(state_ref) = state_of(state) else {
            return PA_ERR_INVALID;
        };
        if source.is_null() {
            return PA_ERR_INVALID;
        }
        let Some(mode_text) = exec_mode_text(mode) else {
            set_message(state_ref, "paL_dostring：mode 只能是 0（python）或 1（pyawa）");
            return PA_ERR_INVALID;
        };
        // SAFETY: source 由调用方保证 NUL 结尾；其余按 pa_exec_string 契约。
        let status = unsafe {
            crate::pa_exec_string(
                state,
                source,
                -1,
                b"<string>\0".as_ptr().cast(),
                mode_text,
                core::ptr::null(),
            )
        };
        // SAFETY: state 已校验存活；paL_execresult 只读写状态/栈。
        unsafe { paL_execresult(state, status) }
    })
}


/// `paL_dofile(st, path, mode)`：执行文件——前置同 [`paL_dostring`]（`int mode` 未定义），
/// 且本层不碰文件系统 ⇒ 未提供。
///
/// # Safety
///
/// `paL_dofile(st, path, mode)`：执行文件并统一收尾（`mode` 语义同 [`paL_dostring`]；
/// 文件经 **`fs` 域**读，无 provider ⇒ `PA_ERR_NOTIMPLEMENTED`，机器错误 ⇒ `PA_ERR_RUNTIME`）。
///
/// # Safety
///
/// 同 [`paL_checkinteger`]；`path` NUL 结尾。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn paL_dofile(
    state: *mut pa_state,
    path: *const c_char,
    mode: i32,
) -> i32 {
    boundary(|| {
        let Some(state_ref) = state_of(state) else {
            return PA_ERR_INVALID;
        };
        if path.is_null() {
            return PA_ERR_INVALID;
        }
        let Some(mode_text) = exec_mode_text(mode) else {
            set_message(state_ref, "paL_dofile：mode 只能是 0（python）或 1（pyawa）");
            return PA_ERR_INVALID;
        };
        // SAFETY: path 由调用方保证 NUL 结尾；mode/opts 按 pa_exec_file 契约。
        let status = unsafe {
            crate::pa_exec_file(state, path, mode_text, core::ptr::null())
        };
        // SAFETY: state 已校验存活。
        unsafe { paL_execresult(state, status) }
    })
}

/// `int mode` → `pa_exec_string` 的 mode 串（`0` python／`1` pyawa）。
fn exec_mode_text(mode: i32) -> Option<*const c_char> {
    match mode {
        0 => Some(b"python\0".as_ptr().cast()),
        1 => Some(b"pyawa\0".as_ptr().cast()),
        _ => None,
    }
}

