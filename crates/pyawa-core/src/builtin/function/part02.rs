// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`function_attribute_descriptor.__set__(obj, value)`** ✓（写覆盖字段，**不**动实例字典 ✓）。
pub(crate) unsafe fn function_attribute_descriptor_set(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(descriptor) = bound else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "descriptor '__set__' needs an argument",
        ));
    };
    let Some(kind) = FunctionAttributeKind::of(instance, descriptor) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "descriptor '__set__' 的 _kind 不合法",
        ));
    };
    // **实参个数照参照** ✓（实测：`__set__ expected 2 arguments, got N` ✓）。
    if args.len() != 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("__set__ expected 2 arguments, got {}", args.len()),
        ));
    }
    let target = args[0];
    let value = args[1];
    let target = function_target(instance, kind, target)?;
    // 参照实测：`__name__`／`__qualname__` 只收 `str`（`str` 子类也收 ✓）；
    // `__doc__`／`__module__` 什么对象都收 ✓。
    match kind {
        FunctionAttributeKind::Name | FunctionAttributeKind::Qualname => {
            if instance.text_of(value).is_none() {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("{} must be set to a string object", kind.attribute_name()),
                ));
            }
        }
        // 参照实测：`__doc__`／`__module__` 的 `__set__` 不收类型限制 ✓。
        FunctionAttributeKind::Doc | FunctionAttributeKind::Module => {}
        // **`__defaults__`**：`None` 或 tuple ✓（参照：`TypeError: __defaults__ must be set to a
        // tuple or None` ✓）。tuple ⇒ 每项各留一份交给函数字段 ✓。
        FunctionAttributeKind::Defaults => {
            let is_none = value == instance.singletons().none();
            let is_tuple = instance.hot_type(HotId::Tuple)
                .is_some_and(|tuple_ty| instance.type_of(value) == tuple_ty);
            if !is_none && !is_tuple {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    "__defaults__ must be set to a tuple or None",
                ));
            }
            // SAFETY: 上面已确认 target 是函数对象。
            let object = unsafe { &*target.as_ptr().cast::<FunctionObject>() };
            let old: Vec<NonNull<Header>> = object.defaults().to_vec();
            let fresh: Vec<NonNull<Header>> = if is_none {
                Vec::new()
            } else {
                // SAFETY: is_tuple 已确认。
                let tuple = unsafe { &*value.as_ptr().cast::<TupleObject>() };
                let mut items = Vec::with_capacity(tuple.len());
                for index in 0..tuple.len() {
                    let item = tuple.item(index).expect("下标在范围内");
                    // SAFETY: 元素由元组持有。
                    unsafe { instance.incref_object(item.as_ptr()) };
                    items.push(item);
                }
                items
            };
            // SAFETY: 仍是同一函数对象（函数字段可写）。
            unsafe { &mut *target.as_ptr().cast::<FunctionObject>() }.set_defaults(fresh);
            for old_item in old {
                // SAFETY: 旧默认值那份由函数字段持有 ⇒ 归还。
                unsafe { instance.release_object(old_item.as_ptr()) };
            }
            return Ok(instance.retain(instance.singletons().none()));
        }
        // **`__kwdefaults__`**：`None` 或 dict ✓（参照：`TypeError: __kwdefaults__ must be set to a
        // dict or None` ✓）。只换字段持有那份 ✓。
        FunctionAttributeKind::Kwdefaults => {
            let is_none = value == instance.singletons().none();
            let is_dict = instance.hot_type(HotId::Dict)
                .is_some_and(|dict_ty| instance.is_subtype(instance.type_of(value), dict_ty));
            if !is_none && !is_dict {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    "__kwdefaults__ must be set to a dict or None",
                ));
            }
            // SAFETY: 上面已确认 target 是函数对象。
            let object = unsafe { &*target.as_ptr().cast::<FunctionObject>() };
            let old = object.kwdefaults();
            let fresh = if is_none { None } else { Some(value) };
            if let Some(mapping) = fresh {
                // 字段接手一份新引用。
                instance.retain(mapping);
            }
            // SAFETY: 仍是同一函数对象（函数字段可写）。
            unsafe { &mut *target.as_ptr().cast::<FunctionObject>() }.set_kwdefaults(fresh);
            if let Some(old) = old {
                // SAFETY: 旧 dict 那份由函数字段持有 ⇒ 归还。
                unsafe { instance.release_object(old.as_ptr()) };
            }
            return Ok(instance.retain(instance.singletons().none()));
        }
    }
    // SAFETY: 上面已确认 target 是函数对象。
    let object = unsafe { &*target.as_ptr().cast::<FunctionObject>() };
    // **本函数接手一份新引用**（字段持有它 ✓）。
    instance.retain(value);
    let previous = replace_override(object, kind, Some(value));
    if let Some(previous) = previous {
        // SAFETY: previous 是旧覆盖值，由本函数负责归还。
        unsafe { instance.release_object(previous.as_ptr()) };
    }
    Ok(instance.retain(instance.singletons().none()))
}

/// **`function_attribute_descriptor.__delete__(obj)`** ✓。
///
/// 参照实测：`__name__`／`__qualname__` 抛 `TypeError: … must be set to a string object` ✓；
/// `__doc__`／`__module__` **可以删**，删完读到 `None` ✓（⇒ 存一个显式的 `None` 覆盖 ✓，
/// 不是"回到 code object 的默认值" ✗）。
pub(crate) unsafe fn function_attribute_descriptor_delete(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(descriptor) = bound else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "descriptor '__delete__' needs an argument",
        ));
    };
    let Some(kind) = FunctionAttributeKind::of(instance, descriptor) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "descriptor '__delete__' 的 _kind 不合法",
        ));
    };
    // **实参个数照参照** ✓（实测 0 ⇒ `TypeError: expected 1 argument, got 0` ✓）。
    if args.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("expected 1 argument, got {}", args.len()),
        ));
    }
    let target = args[0];
    let target = function_target(instance, kind, target)?;
    match kind {
        // 参照的 `__set__` 收到 `NULL` 时就是这句（它把 `NULL` 当"不是 str" ✓）。
        FunctionAttributeKind::Name | FunctionAttributeKind::Qualname => {
            Err(instance.raise_builtin_error(
                "TypeError",
                &format!("{} must be set to a string object", kind.attribute_name()),
            ))
        }
        // `del f.__defaults__`／`del f.__kwdefaults__` ⇒ 清空字段（读回 `None` ✓）。
        FunctionAttributeKind::Defaults => {
            // SAFETY: 上面已确认 target 是函数对象。
            let object = unsafe { &*target.as_ptr().cast::<FunctionObject>() };
            let old: Vec<NonNull<Header>> = object.defaults().to_vec();
            // SAFETY: 同一函数对象；字段可写。
            unsafe { &mut *target.as_ptr().cast::<FunctionObject>() }.set_defaults(Vec::new());
            for item in old {
                // SAFETY: 旧默认值那份由函数字段持有 ⇒ 归还。
                unsafe { instance.release_object(item.as_ptr()) };
            }
            Ok(instance.retain(instance.singletons().none()))
        }
        FunctionAttributeKind::Kwdefaults => {
            // SAFETY: 上面已确认 target 是函数对象。
            let object = unsafe { &*target.as_ptr().cast::<FunctionObject>() };
            let old = object.kwdefaults();
            // SAFETY: 同一函数对象；字段可写。
            unsafe { &mut *target.as_ptr().cast::<FunctionObject>() }.set_kwdefaults(None);
            if let Some(old) = old {
                // SAFETY: 旧 dict 那份由函数字段持有 ⇒ 归还。
                unsafe { instance.release_object(old.as_ptr()) };
            }
            Ok(instance.retain(instance.singletons().none()))
        }
        FunctionAttributeKind::Doc | FunctionAttributeKind::Module => {
            // SAFETY: 上面已确认 target 是函数对象。
            let object = unsafe { &*target.as_ptr().cast::<FunctionObject>() };
            let none = instance.retain(instance.singletons().none());
            if let Some(previous) = replace_override(object, kind, Some(none)) {
                // SAFETY: previous 是旧覆盖值，由本函数负责归还。
                unsafe { instance.release_object(previous.as_ptr()) };
            }
            Ok(instance.retain(instance.singletons().none()))
        }
    }
}
