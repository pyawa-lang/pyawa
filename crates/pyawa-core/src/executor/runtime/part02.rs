// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **未绑定局部槽** ✓（第 277 轮诊断升级）：参照在同样情形给
/// `UnboundLocalError: cannot access local variable '<名>' where it is not associated with a value` ✓
/// ⇒ 照它报，并带上**变量名**（先前只报"槽 N 未绑定（未接线）" ✗ ⇒ 无从下手 ✓）。
pub(crate) fn unbound_local_error(
    instance: &Instance,
    frame: &Frame,
    slot: usize,
) -> ExecError {
    let name = match frame.code() {
        Some(header) => {
            let code = unsafe { &*header.as_ptr().cast::<crate::CodeObject>() };
            localsplus_name(code, slot)
        }
        None => "<未知>".to_owned(),
    };
    instance.raise_builtin_error(
        "UnboundLocalError",
        &format!("cannot access local variable '{name}' where it is not associated with a value"),
    )
}

/// 把 [`Value`] 变成帧值栈要的**新引用**（内联的那几种换算成它们对应的单例）。
pub(crate) fn value_into_raw(instance: &Instance, value: Value<'_>) -> NonNull<Header> {
    let (raw, needs_reference) = match value {
        Value::None => (instance.singletons().none(), true),
        Value::Bool(flag) => (instance.singletons().boolean(flag), true),
        Value::Int(number) => (
            instance
                .singletons()
                .small_int(number)
                .expect("内联整数一定落在单例区间（OM-39）"),
            true,
        ),
        Value::Object(reference) => (reference.into_raw(), false),
    };
    if needs_reference {
        // SAFETY: 单例由实例持有，存活。
        unsafe { instance.incref_object(raw.as_ptr()) };
    }
    raw
}
