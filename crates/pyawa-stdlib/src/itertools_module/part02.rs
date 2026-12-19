// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `itertools.combinations_with_replacement(iterable, r)`：与 `combinations` 同族，但下标
/// **可重复且非降序**（实测 `([1, 2], 3)` 有 4 个结果）。
pub(crate) fn combinations_with_replacement_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "combinations_with_replacement() missing required argument 'iterable' (pos 1)",
        ));
    }
    if args.len() < 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "combinations_with_replacement() missing required argument 'r' (pos 2)",
        ));
    }
    let r = match instance.int_value(args[1]) {
        Some(value) => value,
        None => {
            let type_name = instance.type_name(instance.type_of(args[1]));
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("'{type_name}' object cannot be interpreted as an integer"),
            ));
        }
    };
    if r < 0 {
        return Err(instance.raise_builtin_error("ValueError", "r must be non-negative"));
    }
    let inner = pyawa_core::executor::iter::iter_value(instance, args[0])?;
    let mut items: Vec<NonNull<Header>> = Vec::new();
    loop {
        match pyawa_core::executor::runtime::advance(instance, inner) {
            Ok(Some(item)) => items.push(item),
            Ok(None) => break,
            Err(error) => {
                instance.release(inner);
                for item in items {
                    instance.release(item);
                }
                return Err(error);
            }
        }
    }
    instance.release(inner);
    let pool = instance.new_list(items);
    let iterator = instance.new_combinations_iterator(pool, r, true);
    instance.release(pool);
    Ok(iterator)
}

/// `itertools.permutations(iterable, r=None)`：池**当场物化**；`r` 缺省是池长。
pub(crate) fn permutations_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "permutations() missing required argument 'iterable' (pos 1)",
        ));
    }
    // 池先物化（`r` 缺省要池长）
    let inner = pyawa_core::executor::iter::iter_value(instance, args[0])?;
    let mut items: Vec<NonNull<Header>> = Vec::new();
    loop {
        match pyawa_core::executor::runtime::advance(instance, inner) {
            Ok(Some(item)) => items.push(item),
            Ok(None) => break,
            Err(error) => {
                instance.release(inner);
                for item in items {
                    instance.release(item);
                }
                return Err(error);
            }
        }
    }
    instance.release(inner);
    // 物化时的长度就是池长（stdlib 侧禁 `unsafe`，读不了 list 的载荷）
    let pool_len = items.len() as i64;
    let pool = instance.new_list(items);
    let r = match args.get(1) {
        Some(value) => match instance.int_value(*value) {
            Some(number) => number,
            None => {
                // 实测：与 `combinations` **不同**，这里报 `Expected int as r`
                instance.release(pool);
                return Err(instance.raise_builtin_error("TypeError", "Expected int as r"));
            }
        },
        None => pool_len,
    };
    // 实测：`ValueError: r must be non-negative`
    if r < 0 {
        instance.release(pool);
        return Err(instance.raise_builtin_error("ValueError", "r must be non-negative"));
    }
    let iterator = instance.new_permutations_iterator(pool, r);
    instance.release(pool);
    Ok(iterator)
}

/// `itertools.product(*iterables, repeat=1)`：每个输入**当场物化**（`repeat` 时**复用同一份池**）。
pub(crate) fn product_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let mut repeat = 1i64;
    for (key, value) in kwargs {
        let key_text = instance.text_value(*key).unwrap_or_default();
        if key_text != "repeat" {
            // 实测：消息**带**名字（`product() got an unexpected keyword argument 'nope'`）
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("product() got an unexpected keyword argument '{key_text}'"),
            ));
        }
        repeat = match instance.int_value(*value) {
            Some(number) => number,
            None => {
                let type_name = instance.type_name(instance.type_of(*value));
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("'{type_name}' object cannot be interpreted as an integer"),
                ));
            }
        };
    }
    // 实测：`ValueError: repeat argument cannot be negative`
    if repeat < 0 {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "repeat argument cannot be negative",
        ));
    }
    // 物化每个输入（非可迭代 ⇒ `iter_value` 报实测消息）
    let mut pools: Vec<NonNull<Header>> = Vec::new();
    for argument in args {
        let inner = match pyawa_core::executor::iter::iter_value(instance, *argument) {
            Ok(iterator) => iterator,
            Err(error) => {
                for pool in pools {
                    instance.release(pool);
                }
                return Err(error);
            }
        };
        let mut items: Vec<NonNull<Header>> = Vec::new();
        loop {
            match pyawa_core::executor::runtime::advance(instance, inner) {
                Ok(Some(item)) => items.push(item),
                Ok(None) => break,
                Err(error) => {
                    instance.release(inner);
                    for item in items {
                        instance.release(item);
                    }
                    for pool in pools {
                        instance.release(pool);
                    }
                    return Err(error);
                }
            }
        }
        instance.release(inner);
        pools.push(instance.new_list(items));
    }
    // `repeat`：把同一份池**复用** `repeat` 次
    let mut repeated: Vec<NonNull<Header>> = Vec::new();
    for _ in 0..repeat {
        for pool in &pools {
            repeated.push(instance.retain(*pool));
        }
    }
    let pool_list = instance.new_list(repeated);
    let iterator = instance.new_product_iterator(pool_list);
    instance.release(pool_list);
    for pool in pools {
        instance.release(pool);
    }
    Ok(iterator)
}

/// 建 `itertools` 的命名空间（**新引用** 的 `dict`）。
pub fn build(instance: &Instance) -> NonNull<Header> {
    let namespace = instance.new_dict();
    for (name, handler) in [
        ("count", count_native as pyawa_core::NativeFn),
        ("groupby", groupby_native as pyawa_core::NativeFn),
        ("repeat", repeat_native as pyawa_core::NativeFn),
        ("islice", islice_native as pyawa_core::NativeFn),
        ("takewhile", takewhile_native as pyawa_core::NativeFn),
        ("dropwhile", dropwhile_native as pyawa_core::NativeFn),
        ("filterfalse", filterfalse_native as pyawa_core::NativeFn),
        ("accumulate", accumulate_native as pyawa_core::NativeFn),
        ("starmap", starmap_native as pyawa_core::NativeFn),
        ("cycle", cycle_native as pyawa_core::NativeFn),
        ("pairwise", pairwise_native as pyawa_core::NativeFn),
        ("batched", batched_native as pyawa_core::NativeFn),
        ("zip_longest", zip_longest_native as pyawa_core::NativeFn),
        ("compress", compress_native as pyawa_core::NativeFn),
        ("combinations", combinations_native as pyawa_core::NativeFn),
        ("permutations", permutations_native as pyawa_core::NativeFn),
        ("product", product_native as pyawa_core::NativeFn),
        (
            "combinations_with_replacement",
            combinations_with_replacement_native as pyawa_core::NativeFn,
        ),
    ] {
        let function = make_native(instance, name, handler);
        instance.dict_set(namespace, name, function);
    }
    // **`itertools.chain` 升格成类型**（task-25 ② ✓）：参照里它本来就是 `type`（实例即迭代器 ✓）。
    // 用 `new_attribute_type` 造一个同名"门面类型"：
    // - `__new__` 槽转调 [`chain_new_native`]（构造返回值是**核心的 chain 迭代器** ✓ ⇒
    //   `type(itertools.chain(...)).__name__` 仍是 `chain` ✓）；
    // - 类型字典挂 `from_iterable`（类方法语义 ✓；调用时**不注入 cls**，实参就是 iterable ✓）。
    // **如实偏差** ✗：门面类型与核心迭代器类型不是同一个对象 ⇒ `isinstance(chain(a), itertools.chain)`
    // 本层为 False（参照 True）；`type(itertools.chain)` 的**类别**则与参照一致（都是 `type` ✓）。
    let chain_type = instance.new_attribute_type("chain");
    let chain_new = make_native(instance, "__new__", chain_new_native);
    instance.set_type_attribute(chain_type, "__new__", chain_new);
    let chain_from_iterable = make_native(instance, "from_iterable", chain_from_iterable_native);
    instance.set_type_attribute(chain_type, "from_iterable", chain_from_iterable);
    instance.dict_set(namespace, "chain", chain_type.cast::<Header>());

    // **`count.__next__`** ✓（第 724 轮）：`Lib/threading.py` 的 `_counter = _count().__next__` ✓
    // 与 `Lib/_threading_local.py` 同款 ⇒ 缺它 `import threading` 当场
    // `AttributeError: 'count' object has no attribute '__next__'` ✗（实测 ✓）。
    if let Some(count_type) = instance.type_named("count") {
        let next_native = make_native(instance, "__next__", count_next_native);
        instance.set_type_attribute(count_type, "__next__", next_native);
    }
    let module_name = instance.new_str(NAME);
    instance.dict_set(namespace, "__name__", module_name);
    let doc = instance.new_str(DOC);
    instance.dict_set(namespace, "__doc__", doc);
    namespace
}
