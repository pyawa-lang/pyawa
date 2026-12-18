// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`reversed(<list>)`** ✓（第 227 轮）：给一个 **`list_reverseiterator`** ✓
///（`Lib/_collections_abc.py:75` 要 `type(iter(reversed([])))` ✓）。
///
/// **如实说** ✗：目前只接线 **`list`** ✓（`tuple`／`str`／`range` 一族随后补 ✓ —— 参照给的是**别的**类型名 ✓）。
pub fn reversed_new(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let Some(target) = args.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "reversed expected 1 argument, got 0"));
    };
    // ① **`__reversed__` 优先** ✓（参照口径 ✓：`list`／`dict` 一族自己有它就先用 ✓）。
    if let Some(method) = crate::executor::attribute::attribute_optional(instance, target, "__reversed__")? {
        let result = crate::executor::call::call_value(instance, method, &[], &[]);
        // SAFETY: method 是新引用。
        unsafe { instance.release_object(method.as_ptr()) };
        return result;
    }
    // ③ **`dict` 的键反向** ✓（参照的口径：`dict.__reversed__` ✓）：先取键列表，再**惰性**反向 ✓
    //（`subscript_read(dict, 0)` 是按键查值 ✗，不能走序列协议 ✓）。
    if instance.type_name(instance.type_of(target)) == "dict" {
        // SAFETY: 类型身份刚确认。
        let entries = unsafe { &*target.as_ptr().cast::<DictObject>() }.entries();
        // `new_list` **吃掉**每项引用 ⇒ 各 retain 一份 ✓。
        let items: Vec<NonNull<Header>> = entries
            .iter()
            .map(|(key, _)| instance.retain(*key))
            .collect();
        let list = instance.new_list(items);
        let ty = instance.hot_type(HotId::Reversed).ok_or(crate::ExecError::Unsupported {
            opcode: 0,
            what: "reversed 类型未登记",
        })?;
        // SAFETY: list 是本函数刚造的（新引用 ✓）⇒ 交给迭代器持有 ✓（不必再 incref ✓）。
        let length = unsafe { &*list.as_ptr().cast::<ListObject>() }.items().len();
        let iterator = instance.alloc(IteratorObject::new(ty, list, core::cell::Cell::new(length)));
        return Ok(iterator.into_raw().cast::<Header>());
    }
    // ② **序列协议** ✓（`__len__` ＋ `__getitem__` ⇒ 通用惰性反向迭代器 ✓：tuple／str／range／bytes／自定义 ✓）。
    // 长度走 **`len()` 的同一处实现** ✓（`length_with_protocol` ✓：内建槽与 `__len__` 都认 ✓）。
    let builtin_sequence = matches!(
        instance.type_name(instance.type_of(target)).as_str(),
        "tuple" | "list" | "str" | "range" | "bytes" | "bytearray"
    );
    let has_getitem = crate::executor::attribute::attribute_optional(instance, target, "__getitem__")?.is_some();
    let length = instance.length_with_protocol(target).ok().flatten();
    let Some(length) = length.filter(|_| builtin_sequence || has_getitem) else {
        let name = instance.type_name(instance.type_of(target));
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("'{name}' object is not reversible"),
        ));
    };
    let ty = instance.hot_type(HotId::Reversed).ok_or(crate::ExecError::Unsupported {
        opcode: 0,
        what: "reversed 类型未登记",
    })?;
    // SAFETY: 迭代器对象要**自己那一份**引用。
    unsafe { instance.incref_object(target.as_ptr()) };
    let iterator = instance.alloc(IteratorObject::new(ty, target, core::cell::Cell::new(length)));
    Ok(iterator.into_raw().cast::<Header>())
}
