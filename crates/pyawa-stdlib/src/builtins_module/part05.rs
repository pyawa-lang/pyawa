// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub(crate) fn setattr_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "setattr", args, 3)?;
    let Some(name) = instance.text_of(args[1]) else {
        return Err(instance.raise_builtin_error("TypeError", "attribute name must be string"));
    };
    // **协议口径** ✓（第 706 轮）：core 里那个公开入口负责 `__setattr__` ✓（见它的注释 ✓）。
    // **引用纪律**（task-18 真 bug ✗）：原生函数的实参是 `call_callable` 的**借用视图** ✗
    // —— 而该入口要的是**新引用**（与 `STORE_ATTR` 从值栈弹出的那一份同契约 ✓）⇒ 先自己
    // `retain` 一份再交出 ✓。先前漏了这一份 ✗ ⇒ 属性字典持有一份不存在的引用 ✓；实参是
    // **运行时新建的 dict**（无别处持有 ✓）时当场被释放 ✓ ⇒ 读回该属性 SIGSEGV／
    // misaligned pointer（官方 `test_decorators` 的 `noteargs` 装饰器把 `(*args, **kwds)`
    // 存进函数属性时正撞它 ✓）。普通 tuple 常被 code object 的常量表另持一份 ⇒ 症状被遮住 ✓。
    instance.retain(args[2]);
    instance.set_attribute_with_protocol(args[0], name, args[2])?;
    Ok(instance.retain(instance.singletons().none()))
}

/// 取一个关键字实参（`None` 与"没给"不同 ⇒ 返回 `Option<Option<...>>`）。
pub(crate) fn keyword(
    instance: &Instance,
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
    name: &str,
) -> Result<Option<NonNull<Header>>, ExecError> {
    for (key, value) in kwargs {
        if instance.text_value(*key).as_deref() == Some(name) {
            return Ok(Some(*value));
        }
    }
    Ok(None)
}

/// 关键字里有没有这个名字（不需要值）。
pub(crate) fn has_keyword(kwargs: &[(NonNull<Header>, NonNull<Header>)], instance: &Instance, name: &str) -> bool {
    kwargs
        .iter()
        .any(|(key, _)| instance.text_value(*key).as_deref() == Some(name))
}

/// 拒绝不认识的关键字（实测消息：`min() got an unexpected keyword argument 'reverse'`）。
pub(crate) fn reject_unknown_keywords(
    instance: &Instance,
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
    allowed: &[&str],
    function: &str,
) -> Result<(), ExecError> {
    for (key, _) in kwargs {
        let name = instance.text_value(*key).unwrap_or_default();
        if !allowed.contains(&name.as_str()) {
            let message = format!("{function}() got an unexpected keyword argument '{name}'");
            return Err(instance.raise_builtin_error("TypeError", &message));
        }
    }
    Ok(())
}

/// `min`／`max` 的取值列表：**单实参** ⇒ 迭代它（实测 `'int' object is not iterable`）；
/// **多实参** ⇒ 实参本身就是候选。
pub(crate) fn candidate_items(
    instance: &Instance,
    args: &[NonNull<Header>],
    function: &str,
) -> Result<Vec<NonNull<Header>>, ExecError> {
    if args.is_empty() {
        let message = format!("{function} expected at least 1 argument, got 0");
        return Err(instance.raise_builtin_error("TypeError", &message));
    }
    if args.len() == 1 {
        return match instance.iterable_items(args[0])? {
            Some(items) => Ok(items),
            None => {
                let message = format!("'{}' object is not iterable", type_name(instance, args[0]));
                Err(instance.raise_builtin_error("TypeError", &message))
            }
        };
    }
    Ok(args.iter().map(|item| instance.retain(*item)).collect())
}

/// `min`／`max` 的公共实现：`want` 是"这个序才算更优"。
pub(crate) fn extremum(
    instance: &Instance,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
    function: &str,
    want: core::cmp::Ordering,
) -> Result<NonNull<Header>, ExecError> {
    reject_unknown_keywords(instance, kwargs, &["key", "default"], function)?;
    let key = keyword(instance, kwargs, "key")?;
    // `key=None` 与"没给"同义（实测 `sorted([1], key=None)` 正常）
    let key = match key {
        Some(value) if instance.type_of(value) == instance.singletons().none_type() => None,
        other => other,
    };
    let default_given = has_keyword(kwargs, instance, "default");
    let default = keyword(instance, kwargs, "default")?;
    let items = candidate_items(instance, args, function)?;
    if items.is_empty() {
        if default_given {
            for item in &items {
                instance.release(*item);
            }
            return Ok(instance.retain(default.expect("上面确认过给了")));
        }
        let message = format!("{function}() iterable argument is empty");
        return Err(instance.raise_builtin_error("ValueError", &message));
    }
    let want_max = want == core::cmp::Ordering::Greater;
    let continuation: pyawa_core::KeyContinuation =
        Box::new(move |instance, store| store.extreme(instance, want_max));
    pyawa_core::keyed(instance, items, key, false, None, continuation)
}

/// `min(*args, key=None, default=…)`。
pub(crate) fn min_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    extremum(instance, args, kwargs, "min", core::cmp::Ordering::Less)
}

/// `max(*args, key=None, default=…)`。
pub(crate) fn max_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    extremum(instance, args, kwargs, "max", core::cmp::Ordering::Greater)
}

/// `sorted(iterable, /, *, key=None, reverse=False)`：稳定排序，结果是一个**新列表**。
pub(crate) fn sorted_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    reject_unknown_keywords(instance, kwargs, &["key", "reverse"], "sort")?;
    if args.len() != 1 {
        let message = format!("sorted expected 1 argument, got {}", args.len());
        return Err(instance.raise_builtin_error("TypeError", &message));
    }
    let key = keyword(instance, kwargs, "key")?;
    let key = match key {
        Some(value) if instance.type_of(value) == instance.singletons().none_type() => None,
        other => other,
    };
    let reverse = match keyword(instance, kwargs, "reverse")? {
        Some(value) => instance.bool_value(value).unwrap_or(false),
        None => false,
    };
    let items = match instance.iterable_items(args[0])? {
        Some(items) => items,
        None => {
            let message = format!("'{}' object is not iterable", type_name(instance, args[0]));
            return Err(instance.raise_builtin_error("TypeError", &message));
        }
    };
    let continuation: pyawa_core::KeyContinuation = Box::new(|instance, store| {
        let epilogue: pyawa_core::SortEpilogue = Box::new(|instance, store, perm| {
            store.into_list_permuted(instance, &perm)
        });
        store.sort_suspending(instance, epilogue)
    });
    pyawa_core::keyed(instance, items, key, reverse, None, continuation)
}

// ---- `sum`／`all`／`any`（上一条把迭代入口铺好之后就能做；合约见 `SPEC-c-modules.md` §5.2.2）----

/// 取一个可迭代对象摊成一批**新引用**；不是可迭代的就报实测那条 `TypeError`。
pub(crate) fn items_of(instance: &Instance, object: NonNull<Header>) -> Result<Vec<NonNull<Header>>, ExecError> {
    match instance.iterable_items(object)? {
        Some(items) => Ok(items),
        None => {
            let message = format!("'{}' object is not iterable", type_name(instance, object));
            Err(instance.raise_builtin_error("TypeError", &message))
        }
    }
}

/// `sum(iterable, /, start=0)`：从 `start` 起累加（数值塔内），比不了就报参照实现那条。
pub(crate) fn sum_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    reject_unknown_keywords(instance, kwargs, &[], "sum")?;
    if args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "sum() takes at least 1 positional argument (0 given)",
        ));
    }
    let mut total = match args.get(1) {
        Some(start) => instance.retain(*start),
        None => instance.new_int(0),
    };
    for item in items_of(instance, args[0])? {
        let next = instance.add_values(total, item);
        match next {
            Some(value) => {
                instance.release(total);
                instance.release(item);
                total = value;
            }
            None => {
                // **先取类型名、再释放**（round 133 真 UAF 修 ✗）：先前先 `release(item)` 再
                // `type_name(item)` ⇒ 读已释放对象（`test_statistics` 的 sum(混类型) 实测 SIGSEGV ✓）。
                let message = format!(
                    "unsupported operand type(s) for +: '{}' and '{}'",
                    type_name(instance, total),
                    type_name(instance, item)
                );
                instance.release(total);
                instance.release(item);
                return Err(instance.raise_builtin_error("TypeError", &message));
            }
        }
    }
    Ok(total)
}

/// `all(iterable)`：空 ⇒ `True`。
pub(crate) fn all_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    truth_reducer(instance, args, kwargs, "all", true)
}

/// `any(iterable)`：空 ⇒ `False`。
pub(crate) fn any_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    truth_reducer(instance, args, kwargs, "any", false)
}

/// `all`／`any` 的公共实现：`empty` 是空可迭代时的结果。
pub(crate) fn truth_reducer(
    instance: &Instance,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
    function: &str,
    empty: bool,
) -> Result<NonNull<Header>, ExecError> {
    reject_unknown_keywords(instance, kwargs, &[], function)?;
    if args.len() != 1 {
        // 实测：`all() takes exactly one argument (0 given)`
        let message = format!("{function}() takes exactly one argument ({} given)", args.len());
        return Err(instance.raise_builtin_error("TypeError", &message));
    }
    let mut result = empty;
    for item in items_of(instance, args[0])? {
        let truth = instance.truth_of(item);
        instance.release(item);
        // `any` 见到真就定；`all` 见到假就定
        if truth != empty {
            result = truth;
            break;
        }
    }
    Ok(instance.new_bool(result))
}

/// `__import__(name, globals=None, locals=None, fromlist=(), level=0)` ✓（第 726 轮）：
/// `Lib/encodings/__init__.py:100` 的 `__import__('encodings.' + modname, fromlist=…)` 要它 ✗
/// （缺它 ⇒ `codecs.lookup('cp437')` 当场 `NameError: name '__import__' is not defined` ✓）。
///
/// **如实口径** ✗：只接**绝对**名字（`level != 0` 与相对导入未接 ✓，如实报错 ✓）；
/// **返回顶层模块** ✓（照参照：`fromlist` 为空 ⇒ 顶层 ✓；非空 ⇒ 叶子 ✓ —— 与 `IMPORT_NAME` 同口径 ✓）。
pub(crate) fn import_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(name) = args.first().and_then(|value| instance.text_of(*value)).map(|text| text.to_owned())
    else {
        return Err(instance.raise_builtin_error("TypeError", "__import__() 的第一个实参要是 str"));
    };
    // **kwargs 面**（task-6 修 ✗）：先前的实现**整个忽略关键字** ⇒
    // `__import__(name, fromlist=['*'], level=0)`（`Lib/encodings/__init__.py:100` 的写法 ✓）
    // 的 `fromlist` 被当成空 ⇒ 返回顶层包 ⇒ `encodings.search_function` 取 `mod.getregentry`
    // 拿到包 ⇒ `AttributeError` ⇒ `codecs.lookup('cp932')` 一族**全部**查不到 ✗（同一条因也挡
    // 住 charmap 族）。这里照签名把 `fromlist`／`level` 两格从关键字补上；`globals`／`locals`
    // 按参照忽略 ✓（本层不用它们），其余名字照参照报 `TypeError` ✓。
    let mut fromlist_value = args.get(3).copied();
    let mut level_value = args.get(4).copied();
    for (key, value) in kwargs {
        let Some(keyword) = instance.text_of(*key) else {
            return Err(instance.raise_builtin_error("TypeError", "keywords must be strings"));
        };
        match keyword {
            "globals" | "locals" => {}
            "fromlist" => {
                if fromlist_value.is_none() {
                    fromlist_value = Some(*value);
                }
            }
            "level" => {
                if level_value.is_none() {
                    level_value = Some(*value);
                }
            }
            other => {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("__import__() got an unexpected keyword argument '{other}'"),
                ))
            }
        }
    }
    let level = level_value
        .and_then(|value| instance.int_of(value))
        .and_then(|value| value.to_i64())
        .unwrap_or(0);
    if level != 0 {
        return Err(ExecError::Unsupported {
            opcode: 0,
            what: "__import__：相对导入（level != 0）尚未接线",
        });
    }
    let fromlist_empty = match fromlist_value {
        None => true,
        Some(value) => match instance.tuple_items(value) {
            Some(items) => items.is_empty(),
            None => !instance.truth_of(value),
        },
    };
    let top = name.split('.').next().unwrap_or(&name).to_owned();
    let leaf = pyawa_core::executor::import::import_through_bridge(instance, &name)?;
    let Some(leaf) = leaf else {
        return Err(instance.raise_builtin_error(
            "ModuleNotFoundError",
            &format!("No module named '{name}'"),
        ));
    };
    if fromlist_empty && top != name {
        if let Some(top_module) = pyawa_core::executor::import::import_through_bridge(instance, &top)? {
            return Ok(instance.retain(top_module));
        }
    }
    Ok(instance.retain(leaf))
}
