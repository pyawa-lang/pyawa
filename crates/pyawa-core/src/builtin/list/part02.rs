// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `list.pop` 的下标转换（`PyNumber_Index` 的最小面 ✓）：
/// - `int`（含 `bool`）⇒ 快路径 ✓；
/// - 装不进 `i64` 的大整数 ⇒ `Some(None)`（调用方按"越界"报 ✓）；
/// - 有 `__index__` ⇒ 调它、结果必须是 `int` ✓；
/// - 其余 ⇒ `None`（调用方报 "cannot be interpreted as an integer" ✓）。
pub(crate) fn list_pop_index(
    instance: &Instance,
    value: NonNull<Header>,
) -> Result<Option<Option<i64>>, crate::ExecError> {
    if let Some(integer) = instance.int_of(value) {
        return Ok(Some(integer.to_i64().or(None)));
    }
    if let Some(method) = crate::executor::attribute_optional(instance, value, "__index__")? {
        let outcome = crate::executor::call_value(instance, method, &[], &[]);
        instance.release(method);
        let result = outcome?;
        let converted = instance.int_of(result);
        let type_name = instance.type_name(instance.type_of(result));
        instance.release(result);
        let Some(integer) = converted else {
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("__index__ returned non-int (type {type_name})"),
            ));
        };
        return Ok(Some(integer.to_i64().or(None)));
    }
    Ok(None)
}
/// 见 [`tuple_traverse`]。
pub(crate) unsafe fn list_traverse(ptr: *mut Header, visit: &mut dyn FnMut(*mut Header)) {
    // SAFETY: 同上。
    let object = unsafe { &*ptr.cast::<ListObject>() };
    for value in object.items() {
        visit(value.as_ptr());
    }
}
/// 见 [`tuple_clear`]。
pub(crate) unsafe fn list_clear(ptr: *mut Header, instance: &Instance) {
    // SAFETY: 同上。
    let object = unsafe { &*ptr.cast::<ListObject>() };
    // **必须把元素也取走** ✗（第 206 轮修复 ✓）：只释放不腾空 ⇒ 容器里留着**已释放的指针** ✗
    // ⇒ 容器**若还活着**（复活／二次 `clear` ✓）再用一次就会**再释放一次** ✗。
    for value in core::mem::take(&mut *object.items.borrow_mut()) {
        // SAFETY: 该引用由本对象持有。
        unsafe { instance.release_object(value.as_ptr()) };
    }
}
/// `list()`：空列表。
/// **`list.__init__(self, iterable=(), /)`**（round 110）：**清空后重填** ✓ ——
/// `list_tests.test_init` 钉住「Init clears previous values」「Init overwrites previous values」✓；
/// 先前 `list` 的 `__init__` 取不到（实例上 AttributeError ✗，且 `a.__init__([4,5,6])` 不生效 ✗）。
pub(crate) fn list_init_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    // `list.__init__` 只收一个位置实参（可迭代）；关键字一律不收（参照 `list() takes no keyword
    // arguments` ✓）。
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "list() takes no keyword arguments",
        ));
    }
    if args.len() > 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "list expected at most 1 argument, got {}",
                args.len()
            ),
        ));
    }
    let list = bound_list(instance, bound)?;
    // SAFETY: 绑定的是本实例的 list。
    let object = unsafe { &*list.as_ptr().cast::<ListObject>() };
    while let Some(item) = object.pop_last() {
        unsafe { instance.release_object(item.as_ptr()) };
    }
    if let Some(source) = args.first().copied() {
        // 复用 `list_new` 的"任意可迭代"口径：先收集（各自持一份新引用），再交给列表 ✓。
        let iterator = instance.iter_object(source)?;
        loop {
            match instance.advance_iterator(iterator)? {
                Some(item) => object.append(item),
                None => break,
            }
        }
        unsafe { instance.release_object(iterator.as_ptr()) };
    }
    Ok(instance.retain(instance.singletons().none()))
}

pub unsafe fn list_new(
    class: NonNull<crate::TypeObject>,
    args: &[NonNull<Header>],
    instance: &Instance,
) -> Result<NonNull<Header>, crate::ExecError> {
    // **`list(...)`**（第 184 轮：替掉"只接无参"的形态 ✗ —— `list` 这个名字改成**类型对象**之后，
    // `list(可迭代)` 就走到这里了 ✓）。
    let mut items: Vec<NonNull<Header>> = Vec::new();
    let mut borrowed = true;
    if let Some(source) = args.first() {
        let source_type = instance.type_of(*source);
        let source_ty = instance.type_name(source_type);
        // **子类覆写了 `__iter__` ⇒ 必须走迭代协议**（round 111）：先前按**类型名**走载荷快路 ✗
        // ⇒ `LyingTuple((2,)).__iter__()` 明明只吐 `1`，`list(...)` 却按底层元组给 `[2]` ✗
        //（`seq_tests.test_constructors` 的 `LyingTuple`／`LyingList` ✓）。
        let default_iter = |base: &str| {
            instance
                .type_lookup_owner(source_type, "__iter__")
                .map(|(owner, _)| {
                    Some(owner) == instance.type_named(base)
                        || Some(owner) == instance.hot_type(HotId::Object)
                })
                .unwrap_or(true)
        };
        match source_ty.as_str() {
            "list" if default_iter("list") => {
                items = unsafe { &*source.as_ptr().cast::<ListObject>() }.items().to_vec()
            }
            "tuple" if default_iter("tuple") => {
                items = unsafe { &*source.as_ptr().cast::<TupleObject>() }.items().to_vec()
            }
            "set" | "frozenset" if default_iter(&source_ty) => {
                items = unsafe { &*source.as_ptr().cast::<SetObject>() }.items().to_vec()
            }
            "dict" if default_iter("dict") => {
                items = unsafe { &*source.as_ptr().cast::<DictObject>() }
                    .entries()
                    .into_iter()
                    .map(|(key, _)| key)
                    .collect()
            }
            _ => {
                // **任何可迭代对象** ✓：走**一处真相**的 `iter_object` ＋ `advance_iterator` ✓
                // （`list(迭代器)`／`list(range(…))` 等全靠它 ✓）；这条路给的是**新引用** ✓。
                borrowed = false;
                let iterator = instance.iter_object(*source)?;
                loop {
                    match instance.advance_iterator(iterator)? {
                        Some(item) => items.push(item),
                        None => break,
                    }
                }
                unsafe { instance.release_object(iterator.as_ptr()) };
            }
        }
    }
    if borrowed {
        // 容器那几条支路给的是**借用** ⇒ 逐个取一份新引用交给新列表 ✓。
        for item in &items {
            unsafe { instance.incref_object(item.as_ptr()) };
        }
    }
    Ok(
        instance
            .alloc(ListObject::new(class, core::cell::RefCell::new(items)))
            .into_raw()
            .cast::<Header>(),
    )
}
/// `list` 的 `repr`：`[a, b]`；自引用给 `[...]`（实测）。
///
/// **A-1（round 292）起**：实际生成在 [`crate::builtin_objects::repr_worklist`] 的显式 worklist 里
/// （嵌套容器不再彼此 Rust 递归）；活体遍历／元素持引用／守卫语义都搬在那里（同一个入口）。
pub unsafe fn list_repr(ptr: *mut Header, instance: &Instance) -> Result<String, ExecError> {
    // SAFETY: 槽位契约 ⇒ ptr 指向本类型的存活对象。
    let object = unsafe { NonNull::new_unchecked(ptr) };
    crate::builtin_objects::repr_worklist::container_repr(
        instance,
        object,
        crate::builtin_objects::repr_worklist::ContainerKind::List,
    )
}
