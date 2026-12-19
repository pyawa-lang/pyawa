// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `pow(base, exp)`（第 152 轮）：**整数面** ✓（`pow(2, 10)` ✓；三参数（模）随后补 ✗）。
pub(crate) fn pow_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "pow", args, 2)?;
    if args.len() > 3 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "pow expected at most 3 arguments",
        ));
    }
    // **浮点／混合面＋负指数→浮点**（round 99）：参照 `pow(2,-1)==0.5` ✓、浮点走 `f64::powf`
    // （C `pow` 的边界语义 ✓ —— 官方 `test_pow` 的 `test_powfloat`／`test_bug705231` ✓）。
    // 先前一律报"只接整数／负指数未接线" ✗。
    // 数值统一取 `f64`：**浮点**走 `float_value`、**整数**走 `int_value` 的 `as f64` ✓
    // （`pow(2.0, 0)` 的指数是**整数 0** ✓ —— 只看浮点会漏掉这类混合形态 ✗）。
    let as_float = |value: NonNull<Header>| {
        instance
            .float_value(value)
            .or_else(|| instance.int_value(value).map(|number| number as f64))
    };
    let float_base = as_float(args[0]);
    let float_exponent = as_float(args[1]);
    let is_float_input = |value: NonNull<Header>| {
        instance.type_name(instance.type_of(value)) == "float"
    };
    let wants_float = float_base.is_some()
        && float_exponent.is_some()
        && (is_float_input(args[0]) || is_float_input(args[1]));
    // **负指数的整数输入**（两参）⇒ 参照给浮点结果 ✓（`2**-1 == 0.5` ✓）。
    let integer_negative = args.len() == 2
        && instance.int_of(args[0]).is_some()
        && instance.int_of(args[1]).map(|exponent| exponent.to_i64().unwrap_or(0) < 0).unwrap_or(false);
    if (wants_float || integer_negative) && args.len() == 2 {
        let base = float_base
            .ok_or_else(|| instance.raise_builtin_error("TypeError", "pow() 的底数无法转浮点"))?;
        let exponent = float_exponent
            .ok_or_else(|| instance.raise_builtin_error("TypeError", "pow() 的指数无法转浮点"))?;
        let result = base.powf(exponent);
        if base == 0.0 && exponent < 0.0 {
            return Err(instance.raise_builtin_error(
                "ZeroDivisionError",
                "0.0 cannot be raised to a negative power",
            ));
        }
        return Ok(instance.new_float(result));
    }
    if args.len() == 3 && (wants_float || is_float_input(args[0]) || is_float_input(args[1])) {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "pow() 3rd argument not allowed unless all arguments are integers",
        ));
    }
    let base = instance
        .int_of(args[0])
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "pow() 只接整数或浮点"))?;
    let exponent = instance
        .int_of(args[1])
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "pow() 只接整数或浮点"))?;
    let base = base.to_bigint();
    let exponent = exponent.to_bigint();
    // **两参**：任意精度快速幂 ✓（第 406 轮：先前是 `i64` 的 `wrapping_mul` 循环 ✗ ⇒
    // `pow(10, 10**6)` 直接溢出、`pow(10, 2**61)` 的循环**永不结束** ✓）。
    if args.len() == 2 {
        if exponent.signum() < 0 {
            return Err(instance.raise_builtin_error(
                "NotImplementedError",
                "pow() 的负指数（返回浮点）尚未接线",
            ));
        }
        let value = bigint_pow(&base, &exponent);
        return Ok(instance.new_int_value(pyawa_core::bigint::IntValue::from_big(value)));
    }
    // **三参（模幂）** ✓（第 406 轮）：`_pydecimal.py:6400` 的
    // `pow(10, _PyHASH_MODULUS - 2, _PyHASH_MODULUS)` 在导入期就要它 ✓。
    // 口径照参照实测：结果落 `[0, |m|)`（`m > 0`）／`(m, 0]`（`m < 0`）；
    // **负指数**＝先求模逆（不可逆 ⇒ `ValueError`）再快速幂 ✓；`m == 0` ⇒ `ValueError` ✓。
    let modulus = instance
        .int_of(args[2])
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "pow() 的模数要整数"))?;
    let modulus = modulus.to_bigint();
    if modulus.is_zero() {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "pow() 3rd argument cannot be 0",
        ));
    }
    let negative_modulus = modulus.signum() < 0;
    let magnitude = modulus.abs();
    let one = BigInt::from_i64(1);
    let mut result = if exponent.signum() < 0 {
        // 负指数：底数先规约到 [0, |m|)，再求模逆 ✓
        let reduced = bigint_mod(&base, &magnitude);
        let Some(inverse) = bigint_mod_inverse(&reduced, &magnitude) else {
            return Err(instance.raise_builtin_error(
                "ValueError",
                "base is not invertible for the given modulus",
            ));
        };
        let positive_exponent = exponent.abs();
        bigint_modpow(&inverse, &positive_exponent, &magnitude)
    } else {
        let sign_negative = base.signum() < 0 && !bigint_is_even(&exponent);
        let mut value = bigint_modpow(&bigint_mod(&base.abs(), &magnitude), &exponent, &magnitude);
        if sign_negative && !value.is_zero() {
            value = magnitude.sub(&value);
        }
        value
    };
    if negative_modulus && !result.is_zero() {
        result = result.sub(&magnitude);
    }
    let _ = one;
    Ok(instance.new_int_value(pyawa_core::bigint::IntValue::from_big(result)))
}

/// 任意精度快速幂（`base >= 0` 的指数；平方-乘）。
pub(crate) fn bigint_pow(base: &BigInt, exponent: &BigInt) -> BigInt {
    let mut result = BigInt::from_i64(1);
    let mut factor = base.clone();
    let mut remaining = exponent.clone();
    while !remaining.is_zero() {
        if !bigint_is_even(&remaining) {
            result = result.mul(&factor);
        }
        factor = factor.mul(&factor);
        remaining = remaining.shr(1);
    }
    result
}

/// 快速模幂：`base` 先规约到 `[0, modulus)`；`modulus > 0`。
pub(crate) fn bigint_modpow(base: &BigInt, exponent: &BigInt, modulus: &BigInt) -> BigInt {
    let one = BigInt::from_i64(1);
    if modulus.cmp(&one) == core::cmp::Ordering::Equal {
        return BigInt::from_i64(0);
    }
    // **小模数快路**（round 67）：模数装得下 `u64` 时用 `u128` 逐位乘加 ✓ —— 先前
    // 每步都建 `BigInt`（`mul` ＋ `mod`）✗ ⇒ `pow(a, 2**50000, 小素数)` **3~13 s** ✗
    //（`test_pow.test_big_exp` 的 50000 位指数随机测试因此从"快"变"超时"✓）。
    // `m ≤ u64::MAX` ⇒ `(m-1)^2 < 2^128` ⇒ `u128` 乘法安全 ✓。
    if let Some(m) = modulus.to_u64() {
        let m = m as u128;
        let mut result: u128 = 1 % m;
        let mut factor = bigint_mod(base, modulus).to_u64().unwrap_or(0) as u128 % m;
        let bits = exponent.bit_length();
        for index in 0..bits {
            if exponent.bit(index) {
                result = result * factor % m;
            }
            factor = factor * factor % m;
        }
        return BigInt::from_u64(result as u64);
    }
    let mut result = BigInt::from_i64(1);
    let mut factor = bigint_mod(base, modulus);
    let mut remaining = exponent.clone();
    while !remaining.is_zero() {
        if !bigint_is_even(&remaining) {
            result = bigint_mod(&result.mul(&factor), modulus);
        }
        factor = bigint_mod(&factor.mul(&factor), modulus);
        remaining = remaining.shr(1);
    }
    result
}

/// `value mod modulus`（`modulus > 0` ⇒ 结果落 `[0, modulus)` ✓）。
pub(crate) fn bigint_mod(value: &BigInt, modulus: &BigInt) -> BigInt {
    match value.divmod_floor(modulus) {
        Some((_, remainder)) => remainder,
        None => BigInt::from_i64(0),
    }
}

pub(crate) fn bigint_is_even(value: &BigInt) -> bool {
    bigint_mod(value, &BigInt::from_i64(2)).is_zero()
}

/// 模逆（`modulus > 0`；扩展欧几里得）。不可逆给 `None`（含 `value == 0`）。
pub(crate) fn bigint_mod_inverse(value: &BigInt, modulus: &BigInt) -> Option<BigInt> {
    let one = BigInt::from_i64(1);
    if modulus.cmp(&one) == core::cmp::Ordering::Equal {
        return Some(BigInt::from_i64(0));
    }
    let mut old_r = bigint_mod(value, modulus);
    let mut r = modulus.clone();
    let mut old_s = BigInt::from_i64(1);
    let mut s = BigInt::from_i64(0);
    while !r.is_zero() {
        let (quotient, remainder) = old_r.divmod_floor(&r)?;
        old_r = r;
        r = remainder;
        let next = old_s.sub(&quotient.mul(&s));
        old_s = s;
        s = next;
    }
    if old_r.cmp(&one) != core::cmp::Ordering::Equal {
        return None;
    }
    Some(bigint_mod(&old_s, modulus))
}

/// `divmod(a, b)`（第 152 轮）：**整数面** ✓ ⇒ `(a // b, a % b)` ✓（整除**向下取整**，与参照一致 ✓）。
pub(crate) fn divmod_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "divmod", args, 2)?;
    // **`divmod(complex, …)` ⇒ 参照文案**（task-31；实测
    // `divmod(1+2j, 2)` ⇒ `unsupported operand type(s) for divmod(): 'complex' and 'int'`）。
    if is_complex_instance(instance, args[0]) || is_complex_instance(instance, args[1]) {
        let left = type_name(instance, args[0]);
        let right = type_name(instance, args[1]);
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("unsupported operand type(s) for divmod(): '{left}' and '{right}'"),
        ));
    }
    // **浮点面**（round 87）：`divmod(7.3, 2)` ⇒ `(3.0, 1.3000…)` ✓（参照：商向下取整为 float ✓、
    // 余数与被除数同号规则按 CPython 的 `fmod` ＋ 修正 ✓）。`test_abstract_numbers` 的 `MyReal`
    // 用 `float()` 参与 ✓。
    let float_operand = |value: NonNull<Header>| {
        instance
            .float_value(value)
            .or_else(|| instance.int_value(value).map(|int| int as f64))
    };
    if instance.float_value(args[0]).is_some() || instance.float_value(args[1]).is_some() {
        let (Some(left), Some(right)) = (float_operand(args[0]), float_operand(args[1])) else {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "divmod() 的实参必须是数值",
            ));
        };
        if right == 0.0 {
            return Err(instance.raise_builtin_error(
                "ZeroDivisionError",
                "float divmod()",
            ));
        }
        // CPython 口径（floatobject.c 的 `float_divmod`）：先 `fmod` 再按符号修正 ✓。
        let mut modulo = left % right;
        let mut quotient = (left - modulo) / right;
        if modulo != 0.0 && (right < 0.0) != (modulo < 0.0) {
            modulo += right;
            quotient -= 1.0;
        }
        let quotient = if quotient != 0.0 {
            let floored = quotient.floor();
            if (right < 0.0) != (floored < 0.0) {
                floored + 1.0
            } else {
                floored
            }
        } else {
            quotient
        };
        let pair = instance.new_tuple(vec![
            instance.new_float(quotient),
            instance.new_float(modulo),
        ]);
        return Ok(pair);
    }
    let left = instance.int_value(args[0]);
    let right = instance.int_value(args[1]);
    // **非整数 ⇒ 按 `//` 与 `%` 的协议回退**（round 87）：参照的 `divmod(a, b)` 对自定义对象就是
    // `(a // b, a % b)` ✓（`test_abstract_numbers` 的 `MyReal` 只实现 `__floordiv__`／`__mod__` ✓）。
    let (Some(left), Some(right)) = (left, right) else {
        let quotient = pyawa_core::executor::arithmetic::arithmetic_public(
            instance,
            args[0],
            args[1],
            "//",
            0,
        )?;
        let remainder = pyawa_core::executor::arithmetic::arithmetic_public(
            instance,
            args[0],
            args[1],
            "%",
            0,
        )?;
        let pair = instance.new_tuple(vec![quotient, remainder]);
        return Ok(pair);
    };
    if right == 0 {
        return Err(instance.raise_builtin_error("ZeroDivisionError", "integer division or modulo by zero"));
    }
    // **向下取整**（Python 口径 ✓）：Rust 的 `/` 是向零取整 ✗ ⇒ 自己算 ✓
    let mut quotient = left / right;
    let mut remainder = left % right;
    if remainder != 0 && (remainder < 0) != (right < 0) {
        quotient -= 1;
        remainder += right;
    }
    let pair = instance.new_tuple(vec![instance.new_int(quotient), instance.new_int(remainder)]);
    Ok(pair)
}

/// `round(number[, ndigits])`（第 152 轮）：**整数面** ✓（`round(7) == 7` ✓；浮点面随后补 ✗）。
/// `round(number[, ndigits])`（第 337 轮：**浮点面接上** ✓）。
///
/// 口径**逐条量过** ✓（3.14 实测）：
/// * **不给 `ndigits`** ⇒ 返回 **`int`** ✓（`round(2.5)` ⇒ `2` ✓、`round(3.5)` ⇒ `4` ✓、
///   `round(-0.5)` ⇒ `0` ✓ —— **半数取偶** ✓）；
/// * **给了 `ndigits`** ⇒ 返回 **`float`** ✓（`round(2.675, 2)` ⇒ `2.67` ✓、`round(1234.5678, -2)`
///   ⇒ `1200.0` ✓、`round(2.5, 0)` ⇒ `2.0` ✓）；`int` 给了 `ndigits` 仍返回 **`int`** ✓（`round(7, 2)` ⇒ `7` ✓）；
/// * `ndigits` 不是整数 ⇒ `TypeError: 'float' object cannot be interpreted as an integer` ✓；
/// * 实参没有 `__round__` ⇒ `TypeError: type str doesn't define __round__ method` ✓。
///
/// **半数取偶**用 [`f64::round_ties_even`] ✓（Rust 1.77 起有 ✓）——与参照一致 ✓（不是 `round()` 的
/// "远离零" ✗）。
pub(crate) fn round_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "round", args, 1)?;
    let digits = match args.get(1) {
        None => None,
        Some(value) => match instance.int_value(*value) {
            Some(digits) => Some(digits),
            None => {
                // 照参照：**`bool` 也算整数** ✓（`int_value` 的口径 ✓）；`float` ⇒ 这条消息 ✓
                let what = instance.type_name(instance.type_of(*value));
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("'{what}' object cannot be interpreted as an integer"),
                ));
            }
        },
    };
    // **`int` 一族**：有没有 `ndigits` 都返回 `int` ✓（本层没有大整数 ⇒ 原样返回 ✓）
    if let Some(number) = instance.int_value(args[0]) {
        return Ok(instance.new_int(number));
    }
    let Some(number) = instance.float_value(args[0]) else {
        let what = instance.type_name(instance.type_of(args[0]));
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("type {what} doesn't define __round__ method"),
        ));
    };
    match digits {
        None => Ok(instance.new_int(number.round_ties_even() as i64)),
        Some(digits) if digits >= 0 => {
            // **照参照：按"正确的十进制舍入"** ✓ —— 不是 `number * 10**n` 缩放 ✗。
            // 实测差异：`round(2.675, 2)` 参照给 `2.67` ✓（`2.675` 的二进制真值是
            // `2.67499999999999982…` ⇒ 十进制第 3 位就**不到半** ✓）；而"先乘 100"会得到
            // **正好 267.5** ✗（本层与参照都是 267.5 ✓ 实测过 ✓）⇒ 半数取偶给 268 ⇒ `2.68` ✗。
            // Rust 的 `{:.n}` 用**精确值**做十进制舍入 ✓ ⇒ 与参照同路 ✓。
            let precision = digits.min(17) as usize;
            let text = format!("{number:.precision$}");
            match text.parse::<f64>() {
                Ok(rounded) => Ok(instance.new_float(rounded)),
                Err(_) => Ok(instance.new_float(number)),
            }
        }
        Some(digits) => {
            // `ndigits < 0`：`format!` 做不了 ⇒ 照参照按 10 的幂缩放 ✓（`round(1234.5678, -2)`
            // ⇒ `1200.0` ✓，这一格缩放与参照一致 ✓ 实测过 ✓）。
            // `digits` 是**负数** ⇒ 步长是 `10^(-digits)` ✓（`round(1234.5678, -2)` ⇒ 步长 100 ✓
            // ⇒ `1200.0` ✓）。先前写成 `10^digits`（＝0.01 ✗）⇒ 除以 0.01 等于乘 100 ✗ ⇒
            // 得到 `1234.57` ✗（实测抓到的 ✓）。
            let scale = 10f64.powi((-digits).clamp(0, 308) as i32);
            if scale == 0.0 || !scale.is_finite() {
                return Ok(instance.new_float(number));
            }
            Ok(instance.new_float((number / scale).round_ties_even() * scale))
        }
    }
}

/// `next(iterator[, default])`（第 142 轮；round 294 修 `StopIteration.value`）：推进语义在
/// 核心的 `next_value`（`for` 循环与 `next()` 共用同一套内建迭代器推进；差别只在耗尽时
/// `StopIteration` 的处置 —— `next()` 要把生成器 `return` 值作为 `.value` **原样**抛回／有
/// `default` 时吞掉）。此前这里拿 `Option` 的 `None` 就造空 `StopIteration` ⇒ `.value` 是
/// 空串 ✗（生成器 `return 42` 的 `.value` 丢了）。
pub(crate) fn next_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "next", args, 1)?;
    pyawa_core::executor::iter_advance::next_value(instance, args[0], args.get(1).copied())
}

/// `list([iterable])`（第 130 轮）：空表或把可迭代项收进来 ✓。
pub(crate) fn list_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "list", args, 0)?;
    let items = match args.first() {
        Some(iterable) => instance
            .iterable_items(*iterable)?
            .ok_or_else(|| instance.raise_builtin_error("TypeError", "object is not iterable"))?,
        None => Vec::new(),
    };
    Ok(instance.new_list(items))
}

/// `tuple([iterable])`。
pub(crate) fn tuple_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "tuple", args, 0)?;
    let items = match args.first() {
        Some(iterable) => instance
            .iterable_items(*iterable)?
            .ok_or_else(|| instance.raise_builtin_error("TypeError", "object is not iterable"))?,
        None => Vec::new(),
    };
    Ok(instance.new_tuple(items))
}

/// `set([iterable])`。
pub(crate) fn set_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "set", args, 0)?;
    let items = match args.first() {
        Some(iterable) => instance
            .iterable_items(*iterable)?
            .ok_or_else(|| instance.raise_builtin_error("TypeError", "object is not iterable"))?,
        None => Vec::new(),
    };
    Ok(instance.new_set(items))
}

/// `dict()`（**最小面**：只接无参 ✓；从映射／键值对建表随后补 ✗）。
pub(crate) fn dict_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "dict() 目前只接无参（从映射／键值对建表随后补）",
        ));
    }
    Ok(instance.new_dict())
}

/// `str([object])`：字符串原样返回 ✓，其余走 `repr`（最小面 ✓）。
pub(crate) fn str_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "str", args, 0)?;
    let Some(value) = args.first() else {
        return Ok(instance.new_str(""));
    };
    if instance.type_of(*value) == instance.singletons().str_type() {
        return Ok(instance.retain(*value));
    }
    let text = instance.object_repr(*value)?;
    Ok(instance.new_str(&text))
}

/// `int([value])`：整数原样 ✓、字符串按十进制解析 ✓（最小面 ✓）。
pub(crate) fn int_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "int", args, 0)?;
    let Some(value) = args.first() else {
        return Ok(instance.new_int(0));
    };
    if let Some(number) = instance.int_value(*value) {
        return Ok(instance.new_int(number));
    }
    if let Some(text) = instance.text_of(*value) {
        return match text.trim().parse::<i64>() {
            Ok(number) => Ok(instance.new_int(number)),
            Err(_) => Err(instance.raise_builtin_error(
                "ValueError",
                &format!("invalid literal for int(): {text}"),
            )),
        };
    }
    if let Some(number) = instance.float_value(*value) {
        return Ok(instance.new_int(number as i64));
    }
    // **`int(complex)` ⇒ 参照文案**（task-31；实测 `int(1+2j)` ⇒
    // `int() argument must be a string, a bytes-like object or a real number, not 'complex'` ✓）。
    if is_complex_instance(instance, *value) {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "int() argument must be a string, a bytes-like object or a real number, not 'complex'",
        ));
    }
    Err(instance.raise_builtin_error("TypeError", "int() 只接整数／字符串／浮点（最小面）"))
}

/// `float([value])`：浮点原样 ✓、整数与字符串转换 ✓（最小面 ✓）。
pub(crate) fn float_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "float", args, 0)?;
    let Some(value) = args.first() else {
        return Ok(instance.new_float(0.0));
    };
    if let Some(number) = instance.float_value(*value) {
        return Ok(instance.new_float(number));
    }
    if let Some(number) = instance.int_value(*value) {
        return Ok(instance.new_float(number as f64));
    }
    if let Some(text) = instance.text_of(*value) {
        return match text.trim().parse::<f64>() {
            Ok(number) => Ok(instance.new_float(number)),
            Err(_) => Err(instance.raise_builtin_error(
                "ValueError",
                &format!("could not convert string to float: {text}"),
            )),
        };
    }
    // **`float(complex)` ⇒ 参照文案**（task-31；实测 ⇒
    // `float() argument must be a string or a real number, not 'complex'` ✓）。
    if is_complex_instance(instance, *value) {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "float() argument must be a string or a real number, not 'complex'",
        ));
    }
    Err(instance.raise_builtin_error("TypeError", "float() 只接浮点／整数／字符串（最小面）"))
}

/// `bool([value])`：真假表 ✓（`bool_value` 就是引擎的口径 ✓）。
pub(crate) fn bool_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "bool", args, 0)?;
    let value = match args.first() {
        // **走执行器的通用真假判定**（第 131 轮）：`bool_value` 只认 bool／None ✗
        Some(value) => instance.truthiness_of(*value)?,
        None => false,
    };
    Ok(instance.retain(instance.singletons().boolean(value)))
}

/// `type(object)`：返回它的类型对象 ✓。
pub(crate) fn type_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "type", args, 1)?;
    // **返回既有对象必须 `retain`**（第 131 轮：不 retain ⇒ 调用方释放后 double free ✗）
    Ok(instance.retain(instance.type_of(args[0]).cast()))
}

/// `getattr(object, name[, default])` ✓（对象字典查名 ✓）。
pub(crate) fn getattr_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    // **参照的实参口径**（3.14.4 实测）：关键字**先**拒（`getattr(name="x")` 也报"无关键字实参"），
    // 再查位置实参个数（2..=3）；文案照实测。
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error("TypeError", "getattr() takes no keyword arguments"));
    }
    if args.len() < 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("getattr expected at least 2 arguments, got {}", args.len()),
        ));
    }
    if args.len() > 3 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("getattr expected at most 3 arguments, got {}", args.len()),
        ));
    }
    let Some(name) = instance.text_of(args[1]) else {
        return Err(instance.raise_builtin_error("TypeError", "attribute name must be string"));
    };
    // **走真正的属性通道** ✗（不是"把对象当字典查" ✗ —— 那对非字典是 UB ✓）
    // 这一段内部已经把 AttributeError 吞成 `None` ✓（core `attribute_optional` 的口径）。
    match instance.attribute_optional_of(args[0], name)? {
        Some(found) => return Ok(found),
        None => {}
    }
    // **协议口径** ✓（第 708 轮）：core 里那个公开入口负责 `__getattr__` 回退 ✓。
    // **三参形态要吞掉 `__getattr__` 抛的 AttributeError** ✓（task-34）：CPython 的
    // `getattr(obj, name, default)` 对属性查找链上的一切 AttributeError 都给 default；
    // 两参形态仍原样上抛（原先 `?` 让三参也冒出去 ⇒ `MagicMock()` 在 `NonCallableMock.__init__`
    // 前读 `_mock_methods` 就炸 ✓）。非 AttributeError（用户代码自己抛的）一律不吞 ✓。
    match instance.get_attribute_with_protocol(args[0], name) {
        Ok(Some(found)) => return Ok(found),
        Ok(None) => {}
        Err(error) => {
            let has_default = args.len() == 3;
            if !has_default || !swallow_attribute_error(instance, &error) {
                return Err(error);
            }
        }
    }
    if let Some(default) = args.get(2) {
        return Ok(instance.retain(*default));
    }
    // 参照的"属性缺失"文案带**接收者的类型名**（实测 `getattr(object(), "nope")` ⇒
    // `'object' object has no attribute 'nope'`）；旧文案少了类型名。
    let holder = type_name(instance, args[0]);
    Err(instance.raise_builtin_error(
        "AttributeError",
        &format!("'{holder}' object has no attribute '{name}'"),
    ))
}

/// 把 `ExecError::Raised` 里的 **AttributeError 完整吞掉**（参照的"探测"口径）。
///
/// 返回 `true` ＝ 确实是 AttributeError 且已吞；`false` ＝ 不是（调用方原样上抛）。
/// **阶段 2/A 起**：`Err(Raised)` 里那份是 `RaiseRef` 守卫——`discard()` 一处还清
/// （`Err` 那份 ＋ 若 `pending` 槽仍是它则清槽还槽里那份），不再有"两份所有权手工对齐"。
pub(crate) fn swallow_attribute_error(instance: &Instance, error: &ExecError) -> bool {
    let ExecError::Raised { exception } = error else {
        return false;
    };
    let Some(attribute_error) = instance.type_named("AttributeError") else {
        return false;
    };
    // SAFETY: `Raised` 里的异常对象由实例的 `pending_exception` 保活（存活）。
    if !instance.is_subtype(instance.type_of(exception.get()), attribute_error) {
        return false;
    }
    // **RAII**：`discard` ＝ 旧"清槽（还旧 pending）＋还 `Err` 那份"（幂等，随后的 Drop 不重复）。
    exception.discard();
    true
}

/// `hasattr(object, name)` ✓。
///
/// 参照口径（3.14.4 实测）：`hasattr` 吞 AttributeError（含 `__getattr__` 抛的）⇒ False；
/// **非 AttributeError 原样上抛**（`ValueError: boom` 之类必须继续冒 ✓）。
pub(crate) fn hasattr_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error("TypeError", "hasattr() takes no keyword arguments"));
    }
    if args.len() != 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("hasattr expected 2 arguments, got {}", args.len()),
        ));
    }
    let Some(name) = instance.text_of(args[1]) else {
        return Err(instance.raise_builtin_error("TypeError", "attribute name must be string"));
    };
    let mut present = false;
    // **归还新引用** ✓（`attribute_optional_of` 给的是新引用；旧代码 `.is_some()` 直接丢了 ⇒ 泄漏）。
    match instance.attribute_optional_of(args[0], name)? {
        Some(value) => {
            instance.release(value);
            present = true;
        }
        None => {}
    }
    if !present {
        // 本调用顺序下来到这里时，`attribute_lookup` 必然已失败 ⇒ `Ok(Some)` 只可能来自
        // `__getattr__` 分支（`call_callable` 的新引用）⇒ 也要归还 ✓。
        match instance.get_attribute_with_protocol(args[0], name) {
            Ok(Some(value)) => {
                instance.release(value);
                present = true;
            }
            Ok(None) => {}
            Err(error) => {
                if !swallow_attribute_error(instance, &error) {
                    return Err(error);
                }
            }
        }
    }
    Ok(instance.retain(instance.singletons().boolean(present)))
}

/// **`vars(object)`** ✓（task-25 ① ✓）：就是 `object.__dict__` ✓（实例 ⇒ 那个**可变**字典 ✓ ——
/// `vars(self).update(name=…)` 要它 ✓；类／模块 ⇒ 命名空间映射 ✓）。
/// 没有 `__dict__` ⇒ 照参照报 `TypeError: vars() argument must have __dict__ attribute` ✓。
///
/// **如实范围** ✗：**零参**形态（＝ `locals()`）尚未接线 ✓ —— 本层的函数帧没有"局部名字 → 值"的
/// 映射（只有槽位／cell ✓）；报能定位的 `TypeError` ✓，不静默给错东西 ✓。
pub(crate) fn vars_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(object) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "vars() 的零参形态（＝ locals()）尚未接线",
        ));
    };
    if args.len() > 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("vars() takes at most 1 argument ({} given)", args.len()),
        ));
    }
    // **与 `getattr` 同一条属性通道** ✓（`__getattr__` 回退也照走 ✓）。
    if let Some(found) = instance.attribute_optional_of(object, "__dict__")? {
        return Ok(found);
    }
    if let Some(found) = instance.get_attribute_with_protocol(object, "__dict__")? {
        return Ok(found);
    }
    Err(instance.raise_builtin_error(
        "TypeError",
        "vars() argument must have __dict__ attribute",
    ))
}

/// `globals()`（第 156 轮）：**正在执行的那一帧的全局映射** ✓（`Frame` 的 `globals` 那格 ✓ ——
/// `BC-57` 已保证函数帧取的是函数的 `__globals__` ✓ ⇒ 模块级与函数里都对 ✓）。
/// 没有正在执行的帧（不该发生 ✓）⇒ 如实报错 ✗，不用空字典冒充 ✓。
pub(crate) fn globals_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    match instance.current_globals() {
        Some(globals) => Ok(instance.retain(globals)),
        None => Err(instance.raise_builtin_error(
            "NotImplementedError",
            "globals() 需要正在执行的帧（执行器还没挂上当前帧）",
        )),
    }
}

/// `setattr(object, name, value)`（第 148 轮）：走 `STORE_ATTR` 同一条路 ✓（**一处真相** ✓）。
/// `delattr(obj, name)` —— 删实例属性（与 `DELETE_ATTR` 用同一条通路 ✓）。
pub(crate) fn delattr_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    need_args(instance, "delattr", args, 2)?;
    let Some(name) = instance.text_of(args[1]) else {
        return Err(instance.raise_builtin_error("TypeError", "attribute name must be string"));
    };
    pyawa_core::instance_attribute_delete(instance, args[0], name)?;
    Ok(instance.retain(instance.singletons().none()))
}

