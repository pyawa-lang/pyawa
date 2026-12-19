// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `set.intersection(other, …)`（round 92）：按 `values_equal` 判等；结果顺序按接收者 ✓。
pub(crate) fn set_intersection_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "set.intersection() takes no keyword arguments",
        ));
    }
    let (this, rest) = set_method_receiver(instance, bound, args, "intersection")?;
    if rest.is_empty() {
        // 参照：没有实参 ⇒ 一份拷贝 ✓。
        // **拷贝要自己那份引用**（round 108 真 bug 修 ✗）：`set_items` 给的是**借用**，而 `new_set`
        // 的契约是**接手一批新引用** ⇒ 先前直接把借用交出去 ✗ ⇒ 新集合里的元素**没有计数** ✓
        // （`PYAWA_DANGLING=1` 跑 `test_set` 的 `[set-clear] … 已不在活表` 现场：`set.intersection()`
        // 无参拷贝的元素被原集合先释放 ⇒ 集合收尸时再减一次 ⇒ 悬垂/堆损坏 ✓）。
        let items: Vec<NonNull<Header>> = instance
            .set_items(this)
            .unwrap_or_default()
            .into_iter()
            .map(|item| instance.retain(item))
            .collect();
        return Ok(instance.new_set(items));
    }
    let mut others: Vec<Vec<NonNull<Header>>> = Vec::new();
    for argument in &rest {
        others.push(collect_iterable_owned(instance, *argument)?);
    }
    let contains = |items: &[NonNull<Header>], wanted: NonNull<Header>| -> Result<bool, ExecError> {
        for existing in items {
            if crate::executor::values::values_equal_public(instance, *existing, wanted)? {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let mut kept: Vec<NonNull<Header>> = Vec::new();
    for item in instance.set_items(this).unwrap_or_default() {
        let mut in_all = true;
        for other in &others {
            if !contains(other, item)? {
                in_all = false;
                break;
            }
        }
        if in_all {
            instance.retain(item);
            kept.push(item);
        }
    }
    for other in &others {
        for item in other {
            instance.release(*item);
        }
    }
    Ok(instance.new_set(kept))
}

/// `set.difference(other, …)`（round 92）：接收者里不在任何实参里的元素 ✓（顺序按接收者 ✓）。
pub(crate) fn set_difference_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "set.difference() takes no keyword arguments",
        ));
    }
    let (this, rest) = set_method_receiver(instance, bound, args, "difference")?;
    let mut others: Vec<Vec<NonNull<Header>>> = Vec::new();
    for argument in &rest {
        others.push(collect_iterable_owned(instance, *argument)?);
    }
    let contains = |items: &[NonNull<Header>], wanted: NonNull<Header>| -> Result<bool, ExecError> {
        for existing in items {
            if crate::executor::values::values_equal_public(instance, *existing, wanted)? {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let mut kept: Vec<NonNull<Header>> = Vec::new();
    for item in instance.set_items(this).unwrap_or_default() {
        let mut in_any = false;
        for other in &others {
            if contains(other, item)? {
                in_any = true;
                break;
            }
        }
        if !in_any {
            instance.retain(item);
            kept.push(item);
        }
    }
    for other in &others {
        for item in other {
            instance.release(*item);
        }
    }
    Ok(instance.new_set(kept))
}

/// `set.issubset(other)`（round 92）：接收者的每个元素都在实参里 ✓（实参必须是单个可迭代 ✓）。
pub(crate) fn set_issubset_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, rest) = set_method_receiver(instance, bound, args, "issubset")?;
    let Some(argument) = rest.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "issubset() takes exactly one argument (0 given)",
        ));
    };
    let other = collect_iterable_owned(instance, argument)?;
    let mut missing = false;
    for item in instance.set_items(this).unwrap_or_default() {
        let mut present = false;
        for existing in &other {
            if crate::executor::values::values_equal_public(instance, *existing, item)? {
                present = true;
                break;
            }
        }
        if !present {
            missing = true;
            break;
        }
    }
    for item in other {
        instance.release(item);
    }
    Ok(instance.new_bool(!missing))
}

/// `set.isdisjoint(other)`（round 92）：接收者与实参没有公共元素 ✓。
pub(crate) fn set_isdisjoint_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (this, rest) = set_method_receiver(instance, bound, args, "isdisjoint")?;
    let Some(argument) = rest.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "isdisjoint() takes exactly one argument (0 given)",
        ));
    };
    let other = collect_iterable_owned(instance, argument)?;
    let mut shared = false;
    for item in instance.set_items(this).unwrap_or_default() {
        for existing in &other {
            if crate::executor::values::values_equal_public(instance, *existing, item)? {
                shared = true;
                break;
            }
        }
        if shared {
            break;
        }
    }
    for item in other {
        instance.release(item);
    }
    Ok(instance.new_bool(!shared))
}
