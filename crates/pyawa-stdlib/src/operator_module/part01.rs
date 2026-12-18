// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub const NAME: &str = "operator";

/// 模块的 `__doc__`（与参照同源的一句话）。
pub const DOC: &str = "Operator interface.\n\nThis module exports a set of functions implemented in C corresponding\nto the intrinsic operators of Python.  For example, operator.add(x, y)\nis equivalent to the expression x+y.";

/// 造一个原生可调用对象（**新引用**；与其它模块同一做法）。
pub(crate) fn make_native(instance: &Instance, name: &str, handler: pyawa_core::NativeFn) -> NonNull<Header> {
    let ty = instance
        .type_named("builtin_function_or_method")
        .expect("builtin_function_or_method 在引导期已登记");
    let object = instance.alloc(pyawa_core::BuiltinFunctionObject::new(
        ty,
        Box::leak(name.to_owned().into_boxed_str()),
        core::cell::Cell::new(handler),
    ));
    object.into_raw().cast::<Header>()
}

/// 取**两个**实参；个数不对时按**实测消息**报错（`eq expected 2 arguments, got 1`）。
pub(crate) fn two_arguments<'a>(
    instance: &Instance,
    name: &str,
    args: &'a [NonNull<Header>],
) -> Result<(&'a NonNull<Header>, &'a NonNull<Header>), ExecError> {
    match args {
        [left, right] => Ok((left, right)),
        _ => Err(instance.raise_builtin_error(
            "TypeError",
            &format!("{name} expected 2 arguments, got {}", args.len()),
        )),
    }
}

/// 取**一个**实参（`truth`／`not_` 用；消息与上面那条**不同形**，照实测原文）。
pub(crate) fn one_argument<'a>(
    instance: &Instance,
    args: &'a [NonNull<Header>],
) -> Result<&'a NonNull<Header>, ExecError> {
    match args {
        [only] => Ok(only),
        _ => Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "_operator.truth() takes exactly one argument ({} given)",
                args.len()
            ),
        )),
    }
}

/// `operator.eq(a, b)`。
pub(crate) fn eq_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "eq", args)?;
    // **走完整富比较协议**（round 112，真缺口）：`==` 要派发用户 `__eq__`／反射、`__eq__ = None` 要报
    // `TypeError`、容器与子类优先级照 `COMPARE_OP` 同一处真相 ✓ —— 先前用 `values_equal_public`（**值相等**
    // 快照，不含 dunder 派发）✗ ⇒ `test_binop` 的 `op_sequence(eq, A, A)` 记不到任何调用 ✗。
    // **富结果语义**（round 138）：与 `==` 算子同口径（`test_richcmp.Vector` 的 `operator.eq` 也返回 Vector ✓）。
    use pyawa_core::executor::protocol::RichCompare;
    match pyawa_core::executor::protocol::equality_compare_result(instance, *left, *right, "==", 0)? {
        Some(RichCompare::Value(value)) => return Ok(value),
        Some(RichCompare::Fallback) => return Ok(instance.new_bool(*left == *right)),
        None => {}
    }
    let equal = pyawa_core::executor::protocol::compare_public(instance, *left, *right, "==", 0)?;
    Ok(instance.new_bool(equal))
}

/// `operator.ne(a, b)`。
pub(crate) fn ne_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "ne", args)?;
    // **`!=` 同样走完整协议**（含 `__ne__ = None` 报 `TypeError` 的"None 阻断"语义 ✓）；
    // 富结果语义（round 138）：与 `!=` 算子同口径。
    use pyawa_core::executor::protocol::RichCompare;
    match pyawa_core::executor::protocol::equality_compare_result(instance, *left, *right, "!=", 0)? {
        Some(RichCompare::Value(value)) => return Ok(value),
        Some(RichCompare::Fallback) => return Ok(instance.new_bool(*left != *right)),
        None => {}
    }
    let different = pyawa_core::executor::protocol::compare_public(instance, *left, *right, "!=", 0)?;
    Ok(instance.new_bool(different))
}

/// `operator.is_(a, b)`（身份）。
pub(crate) fn is_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "is_", args)?;
    Ok(instance.new_bool(*left == *right))
}

/// `operator.is_not(a, b)`（身份取反）。
pub(crate) fn is_not_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "is_not", args)?;
    Ok(instance.new_bool(*left != *right))
}

/// `operator.truth(a)`。
pub(crate) fn truth_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let only = one_argument(instance, args)?;
    let value = pyawa_core::executor::truthiness_public(instance, *only, 0)?;
    Ok(instance.new_bool(value))
}

/// `operator.not_(a)`。
pub(crate) fn not_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let only = one_argument(instance, args)?;
    let value = pyawa_core::executor::truthiness_public(instance, *only, 0)?;
    Ok(instance.new_bool(!value))
}

/// 比较族共用的实现（`lt`／`le`／`ge`／`gt` 都走它 ⇒ 一处规则）。
pub(crate) fn ordering_native(
    instance: &Instance,
    name: &str,
    symbol: &str,
    args: &[NonNull<Header>],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, name, args)?;
    // **富结果语义**（round 138）：与 `<` 算子同口径 —— 用户类实现返回**结果对象**本身 ✓
    // （`test_richcmp.Vector` 的 `operator.lt` 也要求返回 Vector ✓）；否则原 bool 兜底 ✓。
    use pyawa_core::executor::protocol::RichCompare;
    match pyawa_core::executor::protocol::order_compare_result(instance, *left, *right, symbol, 0)? {
        Some(RichCompare::Value(value)) => Ok(value),
        Some(RichCompare::Fallback) => Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "'{symbol}' not supported between instances of '{}' and '{}'",
                instance.type_name(instance.type_of(*left)),
                instance.type_name(instance.type_of(*right))
            ),
        )),
        None => {
            let truth =
                pyawa_core::executor::protocol::compare_public(instance, *left, *right, symbol, 0)?;
            Ok(instance.new_bool(truth))
        }
    }
}

/// `operator.lt(a, b)`。
pub(crate) fn lt_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    ordering_native(instance, "lt", "<", args)
}

/// `operator.le(a, b)`。
pub(crate) fn le_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    ordering_native(instance, "le", "<=", args)
}

/// `operator.ge(a, b)`。
pub(crate) fn ge_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    ordering_native(instance, "ge", ">=", args)
}

/// `operator.gt(a, b)`。
pub(crate) fn gt_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    ordering_native(instance, "gt", ">", args)
}

/// `operator.add(a, b)`（本层 `int` 是 `i64`；越界如实报未接线）。
pub(crate) fn add_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "add", args)?;
    // 实测：`add` 对序列就是**拼接**（与 `concat` 同一条路）
    pyawa_core::executor::iter::concat_public(instance, *left, *right, 0)
}

/// `operator.sub(a, b)`。
pub(crate) fn sub_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "sub", args)?;
    pyawa_core::executor::arithmetic::arithmetic_public(instance, *left, *right, "-", 0)
}

/// `operator.mul(a, b)`。
pub(crate) fn mul_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "mul", args)?;
    pyawa_core::executor::arithmetic::arithmetic_public(instance, *left, *right, "*", 0)
}

/// `operator.floordiv(a, b)`。
pub(crate) fn floordiv_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "floordiv", args)?;
    pyawa_core::executor::arithmetic::arithmetic_public(instance, *left, *right, "//", 0)
}

/// `operator.truediv(a, b)`（第 406 轮 ✓）：`fractions.py` 导入期就要它 ✓（`_operator_fallbacks`
/// 拼真除法那组算子 ✓）。
pub(crate) fn truediv_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "truediv", args)?;
    pyawa_core::executor::arithmetic::arithmetic_public(instance, *left, *right, "/", 0)
}

/// `operator.mod(a, b)`。
pub(crate) fn mod_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "mod", args)?;
    pyawa_core::executor::arithmetic::arithmetic_public(instance, *left, *right, "%", 0)
}

/// `operator.pow(a, b)`（本层只做整数指数）。
pub(crate) fn pow_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "pow", args)?;
    pyawa_core::executor::arithmetic::arithmetic_public(instance, *left, *right, "**", 0)
}

/// `operator.neg(a)`。
pub(crate) fn neg_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let only = one_argument(instance, args)?;
    pyawa_core::executor::unary_public(instance, *only, "-", 0)
}

/// `operator.pos(a)`。
pub(crate) fn pos_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let only = one_argument(instance, args)?;
    pyawa_core::executor::unary_public(instance, *only, "+", 0)
}

/// `operator.abs(a)`。
pub(crate) fn abs_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let only = one_argument(instance, args)?;
    pyawa_core::executor::unary_public(instance, *only, "abs", 0)
}

/// `operator.invert(a)`。
pub(crate) fn invert_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let only = one_argument(instance, args)?;
    pyawa_core::executor::unary_public(instance, *only, "~", 0)
}

/// `operator.and_(a, b)`。
pub(crate) fn and_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "and_", args)?;
    pyawa_core::executor::arithmetic::arithmetic_public(instance, *left, *right, "&", 0)
}

/// `operator.or_(a, b)`。
pub(crate) fn or_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "or_", args)?;
    pyawa_core::executor::arithmetic::arithmetic_public(instance, *left, *right, "|", 0)
}

/// `operator.xor(a, b)`。
pub(crate) fn xor_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "xor", args)?;
    pyawa_core::executor::arithmetic::arithmetic_public(instance, *left, *right, "^", 0)
}

/// `operator.lshift(a, b)`。
pub(crate) fn lshift_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "lshift", args)?;
    pyawa_core::executor::arithmetic::arithmetic_public(instance, *left, *right, "<<", 0)
}

/// `operator.rshift(a, b)`。
pub(crate) fn rshift_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "rshift", args)?;
    pyawa_core::executor::arithmetic::arithmetic_public(instance, *left, *right, ">>", 0)
}

/// `operator.is_none(a)`（3.14 新增；判**身份**是不是 `None`）。
pub(crate) fn is_none_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let only = one_argument(instance, args)?;
    Ok(instance.new_bool(*only == instance.singletons().none()))
}

/// `operator.is_not_none(a)`。
pub(crate) fn is_not_none_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let only = one_argument(instance, args)?;
    Ok(instance.new_bool(*only != instance.singletons().none()))
}

/// `operator.index(a)`：`int`／`bool` 原样返回；其余类型照**参照实测**的消息报错。
pub(crate) fn index_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let only = one_argument(instance, args)?;
    if let Some(value) = instance.int_of(*only) {
        // **任意精度**（round 67）：`bool` ⇒ int 1；大整数原值交回 ✓（先前只认 `i64` ✗ ⇒
        // `random.randrange(-10**300, 10**300)` 报 `'int' object cannot be interpreted as an integer` ✗）。
        if value.to_i64().is_some() && instance.type_name(instance.type_of(*only)) == "bool" {
            return Ok(instance.new_int(value.to_i64().unwrap_or_default()));
        }
        return Ok(instance.retain(*only));
    }
    // **`__index__` 协议**（round 67）：参照的 `operator.index` 认它 ✓；
    // 返回非 `int` ⇒ `TypeError: __index__ returned non-int (type X)` ✓。
    if let Some(method) =
        pyawa_core::executor::attribute::attribute_optional(instance, *only, "__index__")
            .ok()
            .flatten()
    {
        let outcome = pyawa_core::executor::call::call_value(instance, method, &[], &[]);
        instance.release(method);
        let result = outcome?;
        if instance.int_of(result).is_none() {
            let kind = instance.type_name(instance.type_of(result)).to_owned();
            instance.release(result);
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("__index__ returned non-int (type {kind})"),
            ));
        }
        return Ok(result);
    }
    let name = instance.type_name(instance.type_of(*only));
    Err(instance.raise_builtin_error(
        "TypeError",
        &format!("'{name}' object cannot be interpreted as an integer"),
    ))
}

/// `operator.contains(容器, 项)`（`b in a` 的函数形态；与 `CONTAINS_OP` 共用实现）。
pub(crate) fn contains_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (container, item) = two_arguments(instance, "contains", args)?;
    let found = pyawa_core::executor::protocol::contains_public(instance, *container, *item, 0)?;
    Ok(instance.new_bool(found))
}

/// `operator.concat(a, b)`（与 `add` **同一条路**：序列拼接／数值相加）。
pub(crate) fn concat_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (left, right) = two_arguments(instance, "concat", args)?;
    pyawa_core::executor::iter::concat_public(instance, *left, *right, 0)
}

/// `operator.call(obj, /, *args, **kwargs)`：把实参转给 `obj`（3.11 新增）。
///
/// 实测：`call(len, [1,2])` ⇒ `2`、`call(int)` ⇒ `0`、`call(1)` ⇒
/// `TypeError: 'int' object is not callable`；`call()` ⇒
/// `TypeError: call expected at least 1 argument, got 0`。
pub(crate) fn call_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some((callee, rest)) = args.split_first() else {
        // 实测：`call()` ⇒ `call expected at least 1 argument, got 0`
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("call expected at least 1 argument, got {}", args.len()),
        ));
    };
    // `call_value` 接手实参表里那些引用；`kwargs` 原样转交（调用方持有）
    pyawa_core::executor::call::call_value(instance, *callee, rest, kwargs)
}

/// `operator.length_hint(obj, default=0)`：有长度就给长度，没有就给 `default`。
///
/// 实测：`length_hint([1,2])` ⇒ `2`、`length_hint("abc")` ⇒ `3`、`length_hint(5)` ⇒ `0`、
/// `length_hint(5, 9)` ⇒ `9`。走核心的**安全**入口 [`pyawa_core::Instance::length_of`]。
/// **`operator.countOf(seq, value)`**（round 185）：等于 `value` 的元素个数 ✓
/// （逐项 `==`：先走富比较（用户 `__eq__`／反射），拿不到结果再退回结构相等 ✓；
/// **序列元素在左** ✓ —— 与 `in` 的迭代回退同口径）。
pub(crate) fn operator_element_equals(
    instance: &Instance,
    item: NonNull<Header>,
    target: NonNull<Header>,
) -> Result<bool, ExecError> {
    match pyawa_core::executor::protocol::equality_compare_result(instance, item, target, "==", 0)? {
        Some(pyawa_core::executor::protocol::RichCompare::Value(value)) => {
            let truth = instance.truthiness_of(value)?;
            instance.release(value);
            Ok(truth)
        }
        _ => pyawa_core::values_equal_public(instance, item, target),
    }
}

pub(crate) fn count_of_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (sequence, target) = two_arguments(instance, "countOf", args)?;
    let iterator = pyawa_core::executor::iter::iter_value(instance, *sequence)?;
    let mut count = 0i64;
    loop {
        match pyawa_core::executor::runtime::advance(instance, iterator) {
            Ok(Some(item)) => {
                let equal = operator_element_equals(instance, item, *target);
                instance.release(item);
                if equal? {
                    count += 1;
                }
            }
            Ok(None) => break,
            Err(error) => {
                instance.release(iterator);
                return Err(error);
            }
        }
    }
    instance.release(iterator);
    Ok(instance.new_int(count))
}

/// **`operator.indexOf(seq, value)`**（round 185）：第一个等于 `value` 的下标 ✓；
/// 找不到 ⇒ `ValueError: sequence.index(x): x not in sequence` ✓（参照文案）。
pub(crate) fn index_of_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let (sequence, target) = two_arguments(instance, "indexOf", args)?;
    let iterator = pyawa_core::executor::iter::iter_value(instance, *sequence)?;
    let mut index = 0i64;
    loop {
        match pyawa_core::executor::runtime::advance(instance, iterator) {
            Ok(Some(item)) => {
                let equal = operator_element_equals(instance, item, *target);
                instance.release(item);
                if equal? {
                    instance.release(iterator);
                    return Ok(instance.new_int(index));
                }
                index += 1;
            }
            Ok(None) => break,
            Err(error) => {
                instance.release(iterator);
                return Err(error);
            }
        }
    }
    instance.release(iterator);
    Err(instance.raise_builtin_error(
        "ValueError",
        "sequence.index(x): x not in sequence",
    ))
}

pub(crate) fn length_hint_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(object) = args.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "length_hint expected at least 1 argument, got {}",
                args.len()
            ),
        ));
    };
    let default = args
        .get(1)
        .and_then(|value| instance.int_value(*value))
        .unwrap_or(0);
    match instance.length_of(*object) {
        Some(length) => Ok(instance.new_int(length as i64)),
        None => Ok(instance.new_int(default)),
    }
}

/// 建 `operator` 模块的命名空间（**新引用** 的 `dict`）。
/// **`operator.itemgetter(*items)`**（第 308 轮）：返回一个**可调用对象** ✓。
///
/// 本层用**绑定方法**形态承载那几个 key ✓（`MethodObject { function, this: keys }` ✓，
/// 与 `[].append` 同一套机制 ✓）。参照语义：调用时**逐个**取下标 ✓ ——
/// 一个 item ⇒ 给**单个值** ✓、多个 ⇒ 给**元组** ✓、零个 ⇒ 给空元组 ✓。
///
/// 动因：上限诊断里 `ImportError: cannot import name 'itemgetter' from 'operator'` × **31** 个模块 ✓。
pub(crate) fn itemgetter_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    // **零个 item 参照就报错** ✓（实测 `operator.itemgetter()` ⇒
    // `TypeError: itemgetter expected 1 argument, got 0` ✓）。
    if args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "itemgetter expected 1 argument, got 0",
        ));
    }
    // **`CX-22`：本 crate `forbid(unsafe_code)`** ✓ ⇒ 一律走核心的**安全入口** ✓
    // （`retain` 与 `tuple_items` ✓，不在 stdlib 里裸解引用 ✗）。
    let mut keys: Vec<NonNull<Header>> = Vec::with_capacity(args.len());
    for key in args {
        keys.push(instance.retain(*key));
    }
    let keys = instance.new_tuple(keys);
    let method_type = instance
        .type_named("builtin_function_or_method")
        .expect("builtin_function_or_method 在引导期已登记");
    let native = instance.alloc(BuiltinFunctionObject::new(
        method_type,
        "itemgetter",
        core::cell::Cell::new(itemgetter_call_native),
    ));
    let native_raw = native.into_raw().cast::<Header>();
    let bound = instance.alloc(MethodObject::new(
        instance.type_named("method").expect("method 已登记"),
        native_raw,
        keys,
    ));
    Ok(bound.into_raw().cast::<Header>())
}

/// `itemgetter` 的**调用面** ✓：`bound` 是 key 元组 ✓、`args[0]` 是被取的对象 ✓。
pub(crate) fn itemgetter_call_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(keys) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "itemgetter 缺少绑定的 key 元组"));
    };
    let Some(target) = args.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "itemgetter expected 1 argument, got 0",
        ));
    };
    let Some(items) = instance.tuple_items(keys) else {
        return Err(instance.raise_builtin_error("TypeError", "itemgetter 的 key 元组不合法"));
    };
    let mut values: Vec<NonNull<Header>> = Vec::with_capacity(items.len());
    for key in items {
        // **与 `obj[key]` 同一处实现** ✓（不另写一套下标规则）。
        values.push(pyawa_core::executor::subscript::subscript_read(instance, *target, key)?);
    }
    if values.len() == 1 {
        Ok(values[0])
    } else {
        Ok(instance.new_tuple(values))
    }
}

/// **`operator.attrgetter(*attrs)`** ✓（task-20 ✓）：与 `itemgetter` **同一套机制** ✓（绑定方法形态 ✓）。
///
/// 参照语义 ✓：调用时逐个取属性 ✓ —— 一个 attr ⇒ 给单个值 ✓、多个 ⇒ 给元组 ✓；
/// **点分路径**（`operator.attrgetter("a.b")` ✓）按 `.` 逐层 `getattr` ✓
/// （`Lib/inspect.py` 正是 `from operator import attrgetter` ✓）。
pub(crate) fn attrgetter_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "attrgetter expected 1 argument, got 0",
        ));
    }
    let mut names: Vec<NonNull<Header>> = Vec::with_capacity(args.len());
    for name in args {
        names.push(instance.retain(*name));
    }
    let names = instance.new_tuple(names);
    let method_type = instance
        .type_named("builtin_function_or_method")
        .expect("builtin_function_or_method 在引导期已登记");
    let native = instance.alloc(BuiltinFunctionObject::new(
        method_type,
        "attrgetter",
        core::cell::Cell::new(attrgetter_call_native),
    ));
    let native_raw = native.into_raw().cast::<Header>();
    let bound = instance.alloc(MethodObject::new(
        instance.type_named("method").expect("method 已登记"),
        native_raw,
        names,
    ));
    Ok(bound.into_raw().cast::<Header>())
}

/// `attrgetter` 的**调用面** ✓：`bound` 是名字元组 ✓、`args[0]` 是被取的对象 ✓。
pub(crate) fn attrgetter_call_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(names) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "attrgetter 缺少绑定的名字元组"));
    };
    let Some(target) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "attrgetter expected 1 argument, got 0",
        ));
    };
    let Some(items) = instance.tuple_items(names) else {
        return Err(instance.raise_builtin_error("TypeError", "attrgetter 的名字元组不合法"));
    };
    let mut values: Vec<NonNull<Header>> = Vec::with_capacity(items.len());
    for name in items {
        let Some(text) = instance.text_of(name) else {
            return Err(instance.raise_builtin_error("TypeError", "attrgetter 的属性名要不是 str 就报错"));
        };
        // **点分路径**：逐层取属性 ✓（`a.b` ⇒ `getattr(getattr(obj, 'a'), 'b')` ✓）。
        let mut current = instance.retain(target);
        for piece in text.split('.') {
            let next = instance.attribute_optional_of(current, piece)?;
            instance.release(current);
            match next {
                Some(value) => current = value,
                None => {
                    return Err(instance.raise_builtin_error(
                        "AttributeError",
                        &format!("'{text}' 取不到属性 '{piece}'"),
                    ))
                }
            }
        }
        values.push(current);
    }
    if values.len() == 1 {
        Ok(values[0])
    } else {
        Ok(instance.new_tuple(values))
    }
}

pub fn build(instance: &Instance) -> NonNull<Header> {
    build_named(instance, NAME, DOC, false)
}

/// **`_operator`**（第 406 轮 ✓）：参照里它是**C 模块**、`operator.py` 是 Python 壳 ✓
/// ⇒ 这里按 `atexit`／`_typing` 的既有形态**再挂一个名字** ✓（同一套函数 ＋ `_compare_digest` ✓）。
pub fn build_underscore(instance: &Instance) -> NonNull<Header> {
    build_named(instance, "_operator", DOC, true)
}

