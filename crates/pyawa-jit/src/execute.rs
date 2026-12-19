// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 进帧准备、调机器码、把结果搬回 [`Value`]（`DESIGN-JIT` §7 的 ABI 那一节）。

use core::ptr::NonNull;
use pyawa_core::{CodeObject, Frame, Header, Instance, PyRef, Value};

use crate::cache::MachineCode;
use crate::call::{CALL_SCRATCH, TAG_BOOL, TAG_INT, TAG_OBJECT, TAG_RAISED};
use crate::result::small_or_object;

/// 生成代码的入口签名（`DESIGN-JIT` §7）。
///
/// `locals`／`kinds` 是**影子数组**（见 `codegen`），`out` 是返回值载荷；`context` 是给中断
/// 回调用的**不透明**指针，`interrupt` 是回调本身。返回标签：`0` 回落／`1` int／`2` bool。
type CompiledFn = unsafe extern "C" fn(
    *mut i64,
    *mut i64,
    *mut i64,
    *const i64,
    *const CodeObject,
    *const (),
    *const (),
) -> u64;

/// 种类字：精确 `int`（与 `codegen` 同口径）。
const KIND_INT: i64 = 0;
/// 种类字：bool。
const KIND_BOOL: i64 = 1;
/// 种类字：**未绑定**（进场时所有非参数槽都从这里开始）。
const KIND_UNBOUND: i64 = 2;
/// 种类字：对象句柄（载荷是 `NonNull<Header>` 的地�址；只供 `LOAD_ATTR`）。
const KIND_OBJECT: i64 = 3;

/// 回边中断回调 —— 生成代码唯一的 Rust 回调，**只**问 `Instance::interrupted()`。
///
/// # Safety
///
/// `context` 必须是 [`run`] 里那个存活着的 `Instance` 指针。
unsafe extern "C" fn interrupt_probe(context: *const ()) -> i64 {
    // SAFETY: `run` 传的是它自己存活的 `&Instance`（见下面的调用点）。
    let instance = unsafe { &*context.cast::<Instance>() };
    i64::from(instance.interrupted())
}

/// 试着让机器码跑完整帧。
///
/// 返回 `None` ＝ 这一帧交给解释器从 `ip = 0` 重跑（**帧未被改动**）；`Some(value)` ＝ 结果是
/// 一份**新引用**（与解释器 `RETURN_VALUE` 同口径，由调用方接手）。
pub fn run<'a>(instance: &'a Instance, code: &CodeObject, frame: &Frame, machine: &MachineCode) -> Option<Value<'a>> {
    let nlocals = frame.local_count();
    if nlocals != machine.nlocals {
        return None;
    }
    // 影子数组：载荷与种类字各一份。精确 int 走 int；其余对象走 `KIND_OBJECT`
    // （只给 `LOAD_ATTR` 当 base 用；任何算术/比较/返回见到它都会回落）。
    // 末尾多留一格给 `LOAD_ATTR` 的 helper 写 payload。
    let total = nlocals + machine.extra_locals;
    // 小函数用栈数组，避免每层递归都做 Vec 分配（超过容量则回落解释器）。
    const INLINE_SLOTS: usize = 64;
    if total + 1 + CALL_SCRATCH > INLINE_SLOTS {
        return None;
    }
    let mut locals = [0i64; INLINE_SLOTS];
    let mut kinds = [KIND_UNBOUND; INLINE_SLOTS];
    for slot in 0..nlocals {
        match frame.local(slot) {
            Ok(Some(raw)) => {
                if instance.type_of(raw) == instance.singletons().int_type() {
                    if let Some(value) = instance.int_value(raw) {
                        locals[slot] = value;
                        kinds[slot] = KIND_INT;
                    } else {
                        // 大整数不进 i64：保留对象 kind，由对象算术 helper 接。
                        locals[slot] = raw.as_ptr() as i64;
                        kinds[slot] = KIND_OBJECT;
                    }
                } else {
                    locals[slot] = raw.as_ptr() as i64;
                    kinds[slot] = KIND_OBJECT;
                }
            }
            // 未绑定：种类字保持 2，生成代码读到它就回落（让解释器抛 `UnboundLocalError`）。
            Ok(None) => {}
            Err(_) => return None,
        }
    }

    // for-x 改写：进帧时把容器长度填进隐藏槽（只接精确 list/tuple；否则回落）。
    for &(container_slot, hidden_slot) in &machine.initialized_locals {
        let raw = match frame.local(container_slot) {
            Ok(Some(raw)) => raw,
            _ => return None,
        };
        let ty = instance.type_of(raw);
        let list = instance.type_named("list")?;
        let tuple = instance.type_named("tuple")?;
        let range = instance.type_named("range")?;
        let dict = instance.type_named("dict")?;
        let set = instance.type_named("set")?;
        let frozenset = instance.type_named("frozenset")?;
        if ty != list && ty != tuple && ty != range && ty != dict && ty != set && ty != frozenset
        {
            return None;
        }
        let length = instance.length_of(raw)?;
        locals[hidden_slot] = length as i64;
        kinds[hidden_slot] = KIND_INT;
    }

    // 全局值在**进帧前**解析成 i64 数组；帧内没有 CALL，所以执行期间不会变。
    // 任一全局缺失／不是精确 int（例如 `len` 这类内建）⇒ 整帧回落。
    const INLINE_GLOBALS: usize = 32;
    if machine.globals.len() > INLINE_GLOBALS {
        return None;
    }
    let mut globals = [0i64; INLINE_GLOBALS];
    let mut global_count = 0usize;
    if !machine.globals.is_empty() {
        let mapping = frame.effective_globals()?;
        for &name_index in &machine.globals {
            let name = code.name_at(name_index)?;
            if machine.object_globals.contains(&name_index) {
                let object = instance
                    .dict_get(mapping, name)
                    .or_else(|| {
                        instance
                            .builtins()
                            .and_then(|builtins| instance.dict_get(builtins, name))
                    })?;
                globals[global_count] = object.as_ptr() as i64;
                global_count += 1;
                continue;
            }
            let object = instance.dict_get(mapping, name)?;
            if instance.type_of(object) != instance.singletons().int_type() {
                return None;
            }
            globals[global_count] = instance.int_value(object)?;
            global_count += 1;
        }
    }

    // 内建调用守卫：全局/内建里 `len`/`abs` 必须仍编译时那个对象，否则整帧回落。
    for &(name_index, expected) in &machine.intrinsics {
        let Some(name) = code.name_at(name_index) else {
            return None;
        };
        let current = frame
            .effective_globals()
            .and_then(|globals| instance.dict_get(globals, name))
            .or_else(|| {
                instance
                    .builtins()
                    .and_then(|builtins| instance.dict_get(builtins, name))
            });
        let Some(current) = current else {
            return None;
        };
        if current.as_ptr() as usize != expected {
            return None;
        }
    }

    // 可调用内建守卫：全局/内建里 `print` 等必须仍编译时那个对象。
    for &(name_index, expected) in &machine.builtin_callables {
        let Some(name) = code.name_at(name_index) else {
            return None;
        };
        let current = frame
            .effective_globals()
            .and_then(|globals| instance.dict_get(globals, name))
            .or_else(|| {
                instance
                    .builtins()
                    .and_then(|builtins| instance.dict_get(builtins, name))
            });
        let Some(current) = current else {
            return None;
        };
        if current.as_ptr() as usize != expected {
            return None;
        }
    }

    let mut out = 0i64;
    let context = (instance as *const Instance).cast::<()>();
    let interrupt = interrupt_probe as *const ();
    // SAFETY: 入口由本线程的 `JITModule` 持有（`machine_code` 的生命周期覆盖本次调用），
    // 签名与 `codegen::compile` 声明的一致；三个指针都指向本次调用存活的局部缓冲。
    let function: CompiledFn = unsafe { core::mem::transmute(machine.entry) };
    let _ = crate::call::take_error();
    crate::attr::begin_frame();
    let tag = unsafe {
        function(
            locals.as_mut_ptr(),
            kinds.as_mut_ptr(),
            &mut out,
            globals.as_ptr(),
            code as *const CodeObject,
            context,
            interrupt,
        )
    };
    match tag {
        TAG_INT => {
            crate::attr::commit_frame(instance, code);
            instance.jit_release_owned();
            Some(small_or_object(instance, out))
        }
        TAG_BOOL => {
            crate::attr::commit_frame(instance, code);
            instance.jit_release_owned();
            Some(Value::Bool(out != 0))
        }
        TAG_OBJECT => {
            let pointer = NonNull::new(out as *mut Header)?;
            let transferred = instance.jit_take_owned(pointer);
            instance.jit_release_owned();
            if !transferred {
                // helper 已交出独立新引用（如尾部对象加法/构造）。
            }
            if let Some(flag) = instance.bool_value(pointer) {
                // SAFETY: 这份新引用由这里释放；返回值规范成 Value::Bool。
                unsafe { instance.release_object(pointer.as_ptr()) };
                return Some(Value::Bool(flag));
            }
            // SAFETY: 返回值是一份新引用（owned 列表里取出，或 helper 直接交出）。
            Some(Value::Object(unsafe { PyRef::from_raw(pointer, instance) }))
        }
        // 调用 helper 已把异常放进 `LAST_ERROR`；**不能**回落重跑。
        TAG_RAISED => {
            instance.jit_release_owned();
            None
        }
        // `TAG_FALLBACK`：写缓冲丢弃，对象从未被改过。
        _ => {
            instance.jit_release_owned();
            crate::attr::discard_frame();
            None
        }
    }
}

/// 跑一个 loop-region：从循环头进入，成功时返回 `(退出 PC, 更新后的 int/bool 局部值)`。
///
/// 区域编译单元只含纯整数子集；对象局部不会在区域内被改写，因此只回写 int/bool 槽。
/// 任何守卫失败都**不改 Frame**，由解释器从循环头继续。
#[allow(unsafe_code)]
pub fn run_region<'a>(
    instance: &'a Instance,
    code: &CodeObject,
    frame: &Frame,
    machine: &MachineCode,
) -> Option<(usize, Vec<(usize, Value<'a>)>)> {
    let nlocals = frame.local_count();
    if nlocals != machine.nlocals {
        return None;
    }
    for &(name_index, expected) in &machine.intrinsics {
        let Some(name) = code.name_at(name_index) else {
            return None;
        };
        let current = frame
            .effective_globals()
            .and_then(|globals| instance.dict_get(globals, name))
            .or_else(|| {
                instance
                    .builtins()
                    .and_then(|builtins| instance.dict_get(builtins, name))
            });
        let Some(current) = current else {
            return None;
        };
        if current.as_ptr() as usize != expected {
            return None;
        }
    }
    let total = nlocals + machine.extra_locals;
    let mut locals = vec![0i64; total + 1 + CALL_SCRATCH];
    let mut kinds = vec![KIND_UNBOUND; total + 1 + CALL_SCRATCH];
    for slot in 0..nlocals {
        match frame.local(slot) {
            Ok(Some(raw)) => {
                if instance.type_of(raw) == instance.singletons().int_type() {
                    if let Some(value) = instance.int_value(raw) {
                        locals[slot] = value;
                        kinds[slot] = KIND_INT;
                    } else {
                        // 大整数不进 i64：保留对象 kind，由对象算术 helper 接。
                        locals[slot] = raw.as_ptr() as i64;
                        kinds[slot] = KIND_OBJECT;
                    }
                } else {
                    locals[slot] = raw.as_ptr() as i64;
                    kinds[slot] = KIND_OBJECT;
                }
            }
            Ok(None) => {}
            Err(_) => return None,
        }
    }
    let initial_locals = locals.clone();
    let initial_kinds = kinds.clone();
    let mut out = 0i64;
    let context = (instance as *const Instance).cast::<()>();
    let interrupt = interrupt_probe as *const ();
    let function: CompiledFn = unsafe { core::mem::transmute(machine.entry) };
    let tag = unsafe {
        function(
            locals.as_mut_ptr(),
            kinds.as_mut_ptr(),
            &mut out,
            [].as_ptr(),
            code as *const CodeObject,
            context,
            interrupt,
        )
    };
    if tag != TAG_INT {
        let _ = crate::call::take_error();
        return None;
    }
    // 合成出口块直接把原 PC 作为 int 返回。
    let pc = usize::try_from(out).ok()?;
    let mut values = Vec::new();
    for slot in 0..nlocals {
        if kinds[slot] != initial_kinds[slot] || locals[slot] != initial_locals[slot] {
            match kinds[slot] {
                KIND_INT => values.push((slot, small_or_object(instance, locals[slot]))),
                KIND_BOOL => values.push((slot, Value::Bool(locals[slot] != 0))),
                _ => {}
            }
        }
    }
    Some((pc, values))
}

/// **对象返回值接管**：owned 对象直接交出；借用对象 retain 后交出。
#[allow(improper_ctypes_definitions)]
pub(crate) unsafe extern "C" fn return_object(instance: *const (), payload: i64) -> i64 {
    let Some(instance) = (unsafe { instance.cast::<Instance>().as_ref() }) else {
        return 0;
    };
    let Some(pointer) = NonNull::new(payload as *mut Header) else {
        return 0;
    };
    if instance.jit_take_owned(pointer) {
        return payload;
    }
    instance.retain(pointer).as_ptr() as i64
}

/// **纯帧非尾值调用 helper**（native ABI 包装）。
#[allow(improper_ctypes_definitions)]
pub(crate) unsafe extern "C" fn call_value(
    instance: *const (),
    code: *const CodeObject,
    callable_payload: i64,
    callable_kind: i64,
    args_payload: *const i64,
    args_kind: *const i64,
    nargs: i64,
    out: *mut i64,
) -> i64 {
    let Some(instance) = (unsafe { instance.cast::<Instance>().as_ref() }) else {
        return 0;
    };
    let Some(code) = (unsafe { code.as_ref() }) else {
        return 0;
    };
    let Ok(nargs) = usize::try_from(nargs) else {
        return 0;
    };
    if nargs > CALL_SCRATCH || args_payload.is_null() || args_kind.is_null() || out.is_null() {
        return 0;
    }
    let mut args = Vec::with_capacity(nargs);
    for index in 0..nargs {
        let payload = unsafe { *args_payload.add(index) };
        let kind = unsafe { *args_kind.add(index) };
        args.push((payload, kind as u8));
    }
    crate::call::call_value_values(
        instance,
        code,
        callable_payload,
        callable_kind,
        &args,
        out,
        true,
    )
}

/// **尾调用 helper**（native ABI 包装）：把 i64 kinds 指针转成共享函数的参数。
#[allow(improper_ctypes_definitions)]
pub(crate) unsafe extern "C" fn call_tail(
    instance: *const (),
    code: *const CodeObject,
    callable_payload: i64,
    callable_kind: i64,
    args_payload: *const i64,
    args_kind: *const i64,
    nargs: i64,
    out: *mut i64,
) -> i64 {
    let Some(instance) = (unsafe { instance.cast::<Instance>().as_ref() }) else {
        return 0;
    };
    let Some(code) = (unsafe { code.as_ref() }) else {
        return 0;
    };
    let Ok(nargs) = usize::try_from(nargs) else {
        return 0;
    };
    if nargs > CALL_SCRATCH {
        return 0;
    }
    let mut args = Vec::with_capacity(nargs);
    for index in 0..nargs {
        args.push((
            unsafe { *args_payload.add(index) },
            unsafe { *args_kind.add(index) as u8 },
        ));
    }
    crate::call::call_tail_values(instance, code, callable_payload, callable_kind, &args, out)
}

/// **len(obj.m()) helper**：方法无参调用后取长度（结果对象释放；异常不回落）。
#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn call_method_len(
    instance: *const (),
    code: *const CodeObject,
    object_payload: i64,
    object_kind: i64,
    name_index: i64,
    out: *mut i64,
) -> i64 {
    let Some(instance) = (unsafe { instance.cast::<Instance>().as_ref() }) else {
        return 0;
    };
    let Some(code) = (unsafe { code.as_ref() }) else {
        return 0;
    };
    let Ok(name_index) = usize::try_from(name_index) else {
        return 0;
    };
    let Some(name) = code.name_at(name_index) else {
        return 0;
    };
    if object_kind != i64::from(KIND_OBJECT) || out.is_null() {
        return 0;
    }
    let Some(object) = NonNull::new(object_payload as *mut Header) else {
        return 0;
    };
    crate::attr::commit_frame(instance, code);
    match instance.call_method_len_for_jit(object, name) {
        Ok(value) => {
            unsafe { *out = value };
            crate::call::TAG_INT as i64
        }
        Err(error) => {
            crate::call::set_error_public(error);
            crate::call::TAG_RAISED as i64
        }
    }
}

/// **方法调用 helper**（tail/discard）：object/name/args 交给 `call_method_tail_values`。
#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn call_method(
    instance: *const (),
    code: *const CodeObject,
    object_payload: i64,
    object_kind: i64,
    name_index: i64,
    args_payload: *const i64,
    args_kind: *const i64,
    nargs: i64,
    out: *mut i64,
) -> i64 {
    let Some(instance) = (unsafe { instance.cast::<Instance>().as_ref() }) else {
        return 0;
    };
    let Some(code) = (unsafe { code.as_ref() }) else {
        return 0;
    };
    let Ok(nargs) = usize::try_from(nargs) else {
        return 0;
    };
    let Ok(name_index) = usize::try_from(name_index) else {
        return 0;
    };
    if nargs > CALL_SCRATCH {
        return 0;
    }
    let mut args = Vec::with_capacity(nargs);
    for index in 0..nargs {
        args.push((
            unsafe { *args_payload.add(index) },
            unsafe { *args_kind.add(index) as u8 },
        ));
    }
    crate::call::call_method_tail_values(
        instance,
        code,
        object_payload,
        object_kind,
        name_index,
        &args,
        out,
    )
}

/// for-each 的下标读取 helper：list/tuple/range/dict 键/set 元素（精确 int）。
#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn iter(
    instance: *const (),
    object: i64,
    index: i64,
    index_kind: i64,
    out: *mut i64,
) -> i64 {
    if instance.is_null() || out.is_null() || index_kind != 0 {
        return 0;
    }
    let Some(instance) = (unsafe { instance.cast::<Instance>().as_ref() }) else {
        return 0;
    };
    let Some(object) = NonNull::new(object as *mut Header) else {
        return 0;
    };
    let Some((value, kind)) = instance.iter_value_at(object, index) else {
        return 0;
    };
    unsafe { *out = value };
    if kind == 0 { 1 } else { 2 }
}

/// 纯内建 `len`/`abs` 的 helper（无副作用，失败整帧回落）。
#[allow(improper_ctypes_definitions)]
pub(crate) unsafe extern "C" fn intrinsic(
    instance: *const (),
    intrinsic: i64,
    a_payload: i64,
    a_kind: i64,
    b_payload: i64,
    b_kind: i64,
    c_payload: i64,
    c_kind: i64,
    out: *mut i64,
) -> i64 {
    let Some(instance) = (unsafe { instance.cast::<Instance>().as_ref() }) else {
        return 0;
    };
    crate::call::intrinsic_value(
        instance, intrinsic, a_payload, a_kind, b_payload, b_kind, c_payload, c_kind, out,
    )
}

/// `STORE_SUBSCR` 的唯一 helper：只暂存精确 list 的精确 int 写。
#[allow(improper_ctypes_definitions)]
pub(crate) unsafe extern "C" fn store_subscr(
    instance: *const (),
    container: i64,
    key_payload: i64,
    key_kind: i64,
    payload: i64,
) -> i64 {
    let Some(instance) = (unsafe { instance.cast::<Instance>().as_ref() }) else {
        return 0;
    };
    let Some(container) = NonNull::new(container as *mut Header) else {
        return 0;
    };
    i64::from(crate::attr::stage_store_subscr(
        instance,
        container,
        key_payload,
        key_kind as u8,
        payload,
    ))
}

/// `BINARY_SUBSCR` 的唯一 helper：只读精确 list/tuple 的精确 int 元素。
#[allow(improper_ctypes_definitions)]
pub(crate) unsafe extern "C" fn subscr(
    instance: *const (),
    object: i64,
    key_payload: i64,
    key_kind: i64,
    out: *mut i64,
) -> i64 {
    let Some(instance) = (unsafe { instance.cast::<Instance>().as_ref() }) else {
        return 0;
    };
    let Some(object) = NonNull::new(object as *mut Header) else {
        return 0;
    };
    let Some(payload) = crate::attr::load_subscr_int(instance, object, key_payload, key_kind as u8) else {
        return 0;
    };
    if out.is_null() {
        return 0;
    }
    // SAFETY: out 指向影子数组末尾的 scratch 槽。
    unsafe { *out = payload };
    1
}

/// `STORE_ATTR` 的唯一 helper：只暂存普通实例字典的 int 写，帧成功才提交。
#[allow(improper_ctypes_definitions)]
pub(crate) unsafe extern "C" fn store_attr(
    instance: *const (),
    code: *const CodeObject,
    object: i64,
    name_index: i64,
    payload: i64,
) -> i64 {
    let Some(instance) = (unsafe { instance.cast::<Instance>().as_ref() }) else {
        return 0;
    };
    let Some(code) = (unsafe { code.as_ref() }) else {
        return 0;
    };
    let Some(object) = NonNull::new(object as *mut Header) else {
        return 0;
    };
    i64::from(crate::attr::stage_store_attr(
        instance,
        code,
        object,
        name_index as usize,
        payload,
    ))
}

/// `LOAD_ATTR` 的唯一 helper：**只查实例字典**，只接精确 `int`。
///
/// 不碰描述符／`__getattr__`／属性协议 ⇒ 不会在 JIT 帧里跑用户代码，也没有副作用。
/// 结果写进 `out`（`locals` 影子数组末尾那一格），返回 `1`；任何不满足都返回 `0`。
#[allow(improper_ctypes_definitions)]
pub(crate) unsafe extern "C" fn load_attr(
    instance: *const (),
    code: *const CodeObject,
    object: i64,
    name_index: i64,
    out: *mut i64,
) -> i64 {
    // SAFETY: 三个指针都由本次 JIT 调用保证存活（`run` 的局部缓冲／Instance／CodeObject）。
    let Some(instance) = (unsafe { instance.cast::<Instance>().as_ref() }) else {
        return 0;
    };
    let Some(code) = (unsafe { code.as_ref() }) else {
        return 0;
    };
    let Some(object) = NonNull::new(object as *mut Header) else {
        return 0;
    };
    // SAFETY: object 是帧里存活的对象（借用，帧持有引用）。
    let Some(payload) = crate::attr::load_attr_int(instance, code, object, name_index as usize) else {
        return 0;
    };
    if out.is_null() {
        return 0;
    }
    // SAFETY: out 指向 `locals` 末尾那一格（调用方保证）。
    unsafe { *out = payload };
    1
}
