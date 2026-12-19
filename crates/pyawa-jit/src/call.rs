// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **调用桥**（`DESIGN-JIT` §7）：JIT 影子参数 ↔ 解释器调用，异常经 `JitOutcome::Raised` 交回。
//!
//! 只用于**尾调用**：调用成功后整帧就返回；异常也不再回落重跑（避免重复副作用）。

use core::ptr::NonNull;
use std::cell::RefCell;

use pyawa_core::{CodeObject, ExecError, Header, Instance, PyRef, Value};

/// 结果标签：回落。
#[allow(dead_code)] // native codegen 用；wasm codegen 不直接引用。
pub const TAG_FALLBACK: u64 = 0;
/// 结果标签：int。
pub const TAG_INT: u64 = 1;
/// 结果标签：bool。
pub const TAG_BOOL: u64 = 2;
/// 结果标签：对象（`out[0]` 是调用 helper 交出的新引用）。
pub const TAG_OBJECT: u64 = 3;
/// 结果标签：调用抛异常（异常在 [`take_error`]，**不回落**）。
pub const TAG_RAISED: u64 = 4;
/// 尾调用参数在影子数组里的最大槽数（`CALL` oparg 上限）。
pub const CALL_SCRATCH: usize = 16;

const KIND_INT: u8 = 0;
const KIND_OBJECT: u8 = 3;

thread_local! {
    static LAST_ERROR: RefCell<Option<ExecError>> = const { RefCell::new(None) };
}

/// 取走并清空调用异常；`None` ＝ 这次 `None` 结果是普通回落。
pub fn take_error() -> Option<ExecError> {
    LAST_ERROR.with(|cell| cell.borrow_mut().take())
}

pub fn set_error_for_host(error: ExecError) {
    set_error(error);
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn set_error_public(error: ExecError) {
    set_error(error);
}

fn set_error(error: ExecError) {
    LAST_ERROR.with(|cell| *cell.borrow_mut() = Some(error));
}

/// **共享尾调用实现**：native helper 与 wasm 导出都走这里。
pub fn call_tail_values(
    instance: &Instance,
    code: &CodeObject,
    callable_payload: i64,
    callable_kind: i64,
    args: &[(i64, u8)],
    out: *mut i64,
) -> i64 {
    if args.len() > CALL_SCRATCH {
        return 0;
    }
    // `out == null` = **丢弃结果**模式：调用成功后把结果 Value 丢掉（不交出引用），
    // 只返回成功/异常标签；调用者随后可以安全地继续（结果已无所有权）。
    let discard = out.is_null();
    let callable = if callable_kind == i64::from(KIND_OBJECT) {
        let Some(pointer) = NonNull::new(callable_payload as *mut Header) else {
            return 0;
        };
        pointer
    } else {
        instance.singletons().small_int(0).expect("0 是小整数")
    };
    let mut values = Vec::with_capacity(args.len());
    for &(payload, kind) in args {
        match kind {
            KIND_INT => {
                if (pyawa_core::SMALL_INT_MIN..=pyawa_core::SMALL_INT_MAX).contains(&payload) {
                    values.push(Value::small_int(payload));
                } else {
                    let pointer = instance.new_int(payload);
                    // SAFETY: `new_int` 返回新引用。
                    values.push(Value::Object(unsafe { PyRef::from_raw(pointer, instance) }));
                }
            }
            1 => values.push(Value::Bool(payload != 0)),
            KIND_OBJECT => {
                let Some(pointer) = NonNull::new(payload as *mut Header) else {
                    return 0;
                };
                // SAFETY: 帧持有这份借用；retain 取得一份新引用。
                let held = instance.retain(pointer);
                values.push(Value::Object(unsafe { PyRef::from_raw(held, instance) }));
            }
            _ => return 0,
        }
    }
    crate::attr::commit_frame(instance, code);
    let is_self = instance.current_function() == Some(callable);
    let result = if is_self {
        match pyawa_core::executor::call_function_direct(
            instance,
            callable,
            &values,
            crate::jit_entry_fast(),
        ) {
            Ok(Some(value)) => Ok(value),
            // 形状不是快速帧（默认值/闭包/变参等）：退回原通用路径。
            Ok(None) => instance.call_function_with_runner(callable, values, crate::jit_entry()),
            Err(error) => Err(error),
        }
    } else {
        instance.call_for_jit(callable, values)
    };
    match result {
        Ok(value) => {
            if discard {
                drop(value);
                return TAG_INT as i64;
            }
            let tag = match value {
                Value::Int(payload) => {
                    unsafe { *out = payload };
                    TAG_INT
                }
                Value::Bool(flag) => {
                    unsafe { *out = if flag { 1 } else { 0 } };
                    TAG_BOOL
                }
                Value::None => {
                    let pointer = instance.retain(instance.singletons().none());
                    unsafe { *out = pointer.as_ptr() as i64 };
                    TAG_OBJECT
                }
                Value::Object(reference) => {
                    unsafe { *out = reference.into_raw().as_ptr() as i64 };
                    TAG_OBJECT
                }
            };
            tag as i64
        }
        Err(error) => {
            set_error(error);
            TAG_RAISED as i64
        }
    }
}

/// `sum(iterable[, start])` 的共享实现：精确容器 + 精确 int 元素 + checked_add。
fn sum_iterable(instance: &Instance, object: NonNull<Header>, start: i64) -> Option<i64> {
    let ty = instance.type_of(object);
    let mut supported = false;
    for name in ["list", "tuple", "range", "dict", "set", "frozenset"] {
        if instance.type_named(name) == Some(ty) {
            supported = true;
            break;
        }
    }
    if !supported {
        return None;
    }
    let length = instance.length_of(object)?;
    let mut total = start;
    for index in 0..length {
        let (value, kind) = instance.iter_value_at(object, index as i64)?;
        if kind == 0 {
            total = total.checked_add(value)?;
        } else {
            // Python 的 bool 是 int：True/False 按 1/0 求和（其它对象仍回落）。
            let pointer = NonNull::new(value as *mut Header)?;
            let bool_type = instance.type_named("bool")?;
            if instance.type_of(pointer) != bool_type {
                return None;
            }
            let flag = instance.bool_value(pointer)?;
            total = total.checked_add(i64::from(flag))?;
        }
    }
    Some(total)
}

/// **共享方法调用实现**（tail/discard）：`object.name(args)` 经 core 绑定后调用。
/// **纯帧非尾值调用**：只接当前函数自调用；结果仅 int/bool 回给 JIT，
/// 对象结果/非自调用返回 0（纯帧可安全回落重跑）。
pub fn call_value_values(
    instance: &Instance,
    code: &CodeObject,
    callable_payload: i64,
    callable_kind: i64,
    args: &[(i64, u8)],
    out: *mut i64,
    allow_object: bool,
) -> i64 {
    if instance.current_function() != NonNull::new(callable_payload as *mut Header) {
        return 0;
    }
    let tag = call_tail_values(
        instance,
        code,
        callable_payload,
        callable_kind,
        args,
        out,
    );
    if tag == TAG_OBJECT as i64 {
        let pointer = NonNull::new(unsafe { *out } as *mut Header);
        if let Some(pointer) = pointer {
            // 大整数结果可展开成 i64 继续走 JIT 值栈。
            let is_int = instance.type_of(pointer) == instance.singletons().int_type();
            let value = if is_int { instance.int_value(pointer) } else { None };
            if let Some(value) = value {
                // SAFETY: 展开后原对象引用由这里释放。
                unsafe { instance.release_object(pointer.as_ptr()) };
                unsafe { *out = value };
                return TAG_INT as i64;
            }
            if allow_object {
                // 对象结果由 JIT 值栈持有；不能先释放。
                instance.jit_own_object(pointer);
                return TAG_OBJECT as i64;
            }
            // SAFETY: 不支持对象 kind 的路径在这里释放。
            unsafe { instance.release_object(pointer.as_ptr()) };
        }
        return 0;
    }
    tag
}

pub fn call_method_tail_values(
    instance: &Instance,
    code: &CodeObject,
    object_payload: i64,
    object_kind: i64,
    name_index: usize,
    args: &[(i64, u8)],
    out: *mut i64,
) -> i64 {
    if args.len() > CALL_SCRATCH || object_kind != i64::from(KIND_OBJECT) {
        return 0;
    }
    let Some(object) = NonNull::new(object_payload as *mut Header) else {
        return 0;
    };
    let Some(name) = code.name_at(name_index) else {
        return 0;
    };
    let mut values = Vec::with_capacity(args.len());
    for &(payload, kind) in args {
        match kind {
            KIND_INT => {
                if (pyawa_core::SMALL_INT_MIN..=pyawa_core::SMALL_INT_MAX).contains(&payload) {
                    values.push(Value::small_int(payload));
                } else {
                    let pointer = instance.new_int(payload);
                    values.push(Value::Object(unsafe { PyRef::from_raw(pointer, instance) }));
                }
            }
            1 => values.push(Value::Bool(payload != 0)),
            KIND_OBJECT => {
                let Some(pointer) = NonNull::new(payload as *mut Header) else {
                    return 0;
                };
                let held = instance.retain(pointer);
                values.push(Value::Object(unsafe { PyRef::from_raw(held, instance) }));
            }
            _ => return 0,
        }
    }
    crate::attr::commit_frame(instance, code);
    match instance.call_method_for_jit(object, name, values) {
        Ok(value) => {
            if out.is_null() {
                drop(value);
                return TAG_INT as i64;
            }
            match value {
                Value::Int(payload) => {
                    unsafe { *out = payload };
                    TAG_INT as i64
                }
                Value::Bool(flag) => {
                    unsafe { *out = if flag { 1 } else { 0 } };
                    TAG_BOOL as i64
                }
                Value::None => {
                    let pointer = instance.retain(instance.singletons().none());
                    unsafe { *out = pointer.as_ptr() as i64 };
                    TAG_OBJECT as i64
                }
                Value::Object(reference) => {
                    unsafe { *out = reference.into_raw().as_ptr() as i64 };
                    TAG_OBJECT as i64
                }
            }
        }
        Err(error) => {
            set_error(error);
            TAG_RAISED as i64
        }
    }
}

/// 纯内建 `len`/`abs` 的求值（无副作用；失败返回 0 让整帧回落）。
pub fn intrinsic_value(
    instance: &Instance,
    intrinsic: i64,
    a_payload: i64,
    a_kind: i64,
    b_payload: i64,
    b_kind: i64,
    c_payload: i64,
    c_kind: i64,
    out: *mut i64,
) -> i64 {
    if out.is_null() {
        return 0;
    }
    match intrinsic {
        1 => {
            if a_kind != i64::from(KIND_OBJECT) {
                return 0;
            }
            let Some(object) = NonNull::new(a_payload as *mut Header) else {
                return 0;
            };
            let ty = instance.type_of(object);
            for name in ["list", "tuple", "str", "dict", "bytes", "bytearray"] {
                if instance.type_named(name) == Some(ty) {
                    let Some(length) = instance.length_of(object) else {
                        return 0;
                    };
                    unsafe { *out = length as i64 };
                    return 1;
                }
            }
            0
        }
        2 => {
            if a_kind != 0 && a_kind != 1 {
                return 0;
            }
            let Some(value) = a_payload.checked_abs() else {
                return 0;
            };
            unsafe { *out = value };
            1
        }
        3 | 4 => {
            if (a_kind != 0 && a_kind != 1) || (b_kind != 0 && b_kind != 1) {
                return 0;
            }
            let value = if intrinsic == 3 {
                a_payload.min(b_payload)
            } else {
                a_payload.max(b_payload)
            };
            unsafe { *out = value };
            1
        }
        25 => {
            let (object, count) = if a_kind == 3 && (b_kind == 0 || b_kind == 1) {
                (a_payload, b_payload)
            } else if b_kind == 3 && (a_kind == 0 || a_kind == 1) {
                (b_payload, a_payload)
            } else {
                return 0;
            };
            let Some(object) = NonNull::new(object as *mut Header) else {
                return 0;
            };
            let Some(value) = instance.exact_mul_len(object, count) else {
                return 0;
            };
            unsafe { *out = value };
            1
        }
        24 => {
            if a_kind != 3 || b_kind != 3 {
                return 0;
            }
            let Some(left) = NonNull::new(a_payload as *mut Header) else {
                return 0;
            };
            let Some(right) = NonNull::new(b_payload as *mut Header) else {
                return 0;
            };
            let Some(value) = instance.exact_add_len(left, right) else {
                return 0;
            };
            unsafe { *out = value };
            1
        }
        23 => {
            // 大整数乘法：至少一侧是精确 int 对象时走核心算术，结果仍是新引用对象。
            let left_object = if a_kind == 3 {
                NonNull::new(a_payload as *mut Header).filter(|pointer| {
                    instance.type_of(*pointer) == instance.singletons().int_type()
                })
            } else {
                None
            };
            let right_object = if b_kind == 3 {
                NonNull::new(b_payload as *mut Header).filter(|pointer| {
                    instance.type_of(*pointer) == instance.singletons().int_type()
                })
            } else {
                None
            };
            let left_numeric = a_kind == 0 || a_kind == 1 || left_object.is_some();
            let right_numeric = b_kind == 0 || b_kind == 1 || right_object.is_some();
            // 两边都是 i64 且乘积不溢出 ⇒ 交回整数路径；可能溢出时才走对象算术。
            let overflows_i64 = if a_kind <= 1 && b_kind <= 1 {
                let product = i128::from(a_payload) * i128::from(b_payload);
                product < i128::from(i64::MIN) || product > i128::from(i64::MAX)
            } else {
                false
            };
            if left_numeric && right_numeric && (overflows_i64 || a_kind == 3 || b_kind == 3) {
                let left_owned = a_kind != 3;
                let right_owned = b_kind != 3;
                let left = if left_owned {
                    instance.new_int(a_payload)
                } else {
                    left_object.expect("a_kind==3 且已校验 int")
                };
                let right = if right_owned {
                    instance.new_int(b_payload)
                } else {
                    right_object.expect("b_kind==3 且已校验 int")
                };
                let result = pyawa_core::executor::arithmetic::arithmetic_public(
                    instance, left, right, "*", 0,
                );
                if left_owned {
                    // SAFETY: 临时 int 对象由本次 helper 持有。
                    unsafe { instance.release_object(left.as_ptr()) };
                }
                if right_owned {
                    // SAFETY: 同上。
                    unsafe { instance.release_object(right.as_ptr()) };
                }
                return match result {
                    Ok(value) => {
                        unsafe { *out = value.as_ptr() as i64 };
                        1
                    }
                    Err(_) => 0,
                };
            }
            let (object, count) = if a_kind == 3 && (b_kind == 0 || b_kind == 1) {
                (a_payload, b_payload)
            } else if b_kind == 3 && (a_kind == 0 || a_kind == 1) {
                (b_payload, a_payload)
            } else {
                return 0;
            };
            let Some(object) = NonNull::new(object as *mut Header) else {
                return 0;
            };
            let Some(value) = instance.exact_repeat(object, count) else {
                return 0;
            };
            unsafe { *out = value.as_ptr() as i64 };
            1
        }
        22 => {
            if a_kind != 3 || b_kind != 3 {
                return 0;
            }
            let Some(left) = NonNull::new(a_payload as *mut Header) else {
                return 0;
            };
            let Some(right) = NonNull::new(b_payload as *mut Header) else {
                return 0;
            };
            let Some(value) = instance.exact_add(left, right) else {
                return 0;
            };
            unsafe { *out = value.as_ptr() as i64 };
            1
        }
        18..=21 => {
            let compare = |left: i64, right: i64| match intrinsic {
                18 => left < right,
                19 => left <= right,
                20 => left > right,
                _ => left >= right,
            };
            let result = if (a_kind == 0 || a_kind == 1) && (b_kind == 0 || b_kind == 1) {
                compare(a_payload, b_payload)
            } else if a_kind == 3 && b_kind == 3 {
                let Some(left) = NonNull::new(a_payload as *mut Header) else {
                    return 0;
                };
                let Some(right) = NonNull::new(b_payload as *mut Header) else {
                    return 0;
                };
                let Some(order) = instance.exact_value_compare(left, right) else {
                    return 0;
                };
                match intrinsic {
                    18 => order == std::cmp::Ordering::Less,
                    19 => order != std::cmp::Ordering::Greater,
                    20 => order == std::cmp::Ordering::Greater,
                    _ => order != std::cmp::Ordering::Less,
                }
            } else {
                return 0;
            };
            unsafe { *out = i64::from(result) };
            1
        }
        16 | 17 => {
            let equal = if (a_kind == 0 || a_kind == 1) && (b_kind == 0 || b_kind == 1) {
                a_payload == b_payload
            } else if a_kind == 3 && b_kind == 3 {
                let Some(left) = NonNull::new(a_payload as *mut Header) else {
                    return 0;
                };
                let Some(right) = NonNull::new(b_payload as *mut Header) else {
                    return 0;
                };
                let Some(equal) = instance.exact_value_equal(left, right) else {
                    return 0;
                };
                equal
            } else if (a_kind == 3 && (b_kind == 0 || b_kind == 1))
                || (b_kind == 3 && (a_kind == 0 || a_kind == 1))
            {
                // 精确 str 与 int 的 == 恒 False；非 str 对象仍回落。
                let pointer = if a_kind == 3 {
                    NonNull::new(a_payload as *mut Header)
                } else {
                    NonNull::new(b_payload as *mut Header)
                };
                let Some(pointer) = pointer else {
                    return 0;
                };
                let Some(str_type) = instance.type_named("str") else {
                    return 0;
                };
                if instance.type_of(pointer) != str_type {
                    return 0;
                }
                false
            } else {
                return 0;
            };
            let value = if intrinsic == 16 { equal } else { !equal };
            unsafe { *out = i64::from(value) };
            1
        }
        14 | 15 => {
            if a_kind != 0 && a_kind != 1 {
                return 0;
            }
            let magnitude = a_payload.unsigned_abs();
            let value = if intrinsic == 14 {
                i64::from(64 - magnitude.leading_zeros())
            } else {
                i64::from(magnitude.count_ones())
            };
            unsafe { *out = value };
            1
        }
        12 => {
            if a_kind != i64::from(KIND_OBJECT) {
                return 0;
            }
            let Some(object) = NonNull::new(a_payload as *mut Header) else {
                return 0;
            };
            let Some(total) = sum_iterable(instance, object, 0) else {
                return 0;
            };
            unsafe { *out = total };
            1
        }
        13 => {
            if a_kind != i64::from(KIND_OBJECT) || (b_kind != 0 && b_kind != 1) {
                return 0;
            }
            let Some(object) = NonNull::new(a_payload as *mut Header) else {
                return 0;
            };
            let Some(total) = sum_iterable(instance, object, b_payload) else {
                return 0;
            };
            unsafe { *out = total };
            1
        }
        11 => {
            if (a_kind != 0 && a_kind != 1)
                || (b_kind != 0 && b_kind != 1)
                || (c_kind != 0 && c_kind != 1)
                || b_payload < 0
                || c_payload <= 0
            {
                return 0;
            }
            let modulus = c_payload as u128;
            let mut base = (a_payload.rem_euclid(c_payload)) as u128;
            let mut exponent = b_payload as u128;
            let mut accumulator = 1u128 % modulus;
            while exponent > 0 {
                if exponent & 1 != 0 {
                    accumulator = accumulator * base % modulus;
                }
                base = base * base % modulus;
                exponent >>= 1;
            }
            let Ok(value) = i64::try_from(accumulator) else {
                return 0;
            };
            unsafe { *out = value };
            1
        }
        10 => {
            if (a_kind != 0 && a_kind != 1) || (b_kind != 0 && b_kind != 1) {
                return 0;
            }
            let Ok(exponent) = u32::try_from(b_payload) else {
                return 0;
            };
            let Some(value) = a_payload.checked_pow(exponent) else {
                return 0;
            };
            unsafe { *out = value };
            1
        }
        8 | 9 => {
            if (a_kind != 0 && a_kind != 1)
                || (b_kind != 0 && b_kind != 1)
                || (c_kind != 0 && c_kind != 1)
            {
                return 0;
            }
            let value = if intrinsic == 8 {
                a_payload.min(b_payload).min(c_payload)
            } else {
                a_payload.max(b_payload).max(c_payload)
            };
            unsafe { *out = value };
            1
        }
        5 => {
            if a_kind != 0 && a_kind != 1 {
                return 0;
            }
            unsafe { *out = a_payload };
            1
        }
        6 => {
            if a_kind != i64::from(KIND_OBJECT) {
                return 0;
            }
            let Some(object) = NonNull::new(a_payload as *mut Header) else {
                return 0;
            };
            let Some(str_type) = instance.type_named("str") else {
                return 0;
            };
            if instance.type_of(object) != str_type {
                return 0;
            }
            let Some(text) = instance.text_of(object) else {
                return 0;
            };
            let mut chars = text.chars();
            let Some(character) = chars.next() else {
                return 0;
            };
            if chars.next().is_some() {
                return 0;
            }
            unsafe { *out = character as i64 };
            1
        }
        7 => {
            if a_kind != 0 && a_kind != 1 {
                return 0;
            }
            unsafe { *out = i64::from(a_payload != 0) };
            1
        }
        _ => 0,
    }
}
