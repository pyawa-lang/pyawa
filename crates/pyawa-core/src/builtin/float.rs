// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`float` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `float_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：（无） ✓；
//! * `use` 块照抄原文件 ✓（`cargo fix` 随后删多余的 ✓），缺失项由自愈循环补 ✓。

use crate::HotId;
use core::cell::Cell;
use crate::builtin_objects::{BuiltinFunctionObject, FloatObject, MethodObject, NativeFn};
use crate::executor::ExecError;
use core::ptr::NonNull;
use crate::header::Header;
use crate::instance::Instance;


/// **`float` 的方法面**（第 352 轮）：`is_integer` ✓ 与 `as_integer_ratio` ✓
/// （`dir(float)` 里最常用的两件 ✓；先前 `float` 类型**根本没有 getattr 槽** ✗ ⇒ 一律 AttributeError ✓）。
pub unsafe fn float_getattr(
    ptr: *mut Header,
    name: &str,
    instance: &Instance,
) -> Option<NonNull<Header>> {
    // **数值属性**（round 66）：`float.real`（自身）与 `float.imag`（恒 `0.0`）✓ ——
    // `decimal.py` 的 `_convert_for_comparison` 会读 `other.imag` ✓（`test_numeric_tower` 实测 ✓）。
    if name == "real" {
        // SAFETY: ptr 是本类型的存活对象。
        unsafe { instance.incref_object(ptr) };
        return Some(unsafe { NonNull::new_unchecked(ptr) });
    }
    if name == "imag" {
        return Some(instance.new_float(0.0));
    }
    // **`float.conjugate()`**（round 87）：`numbers.Real` 的抽象接口要求它 ✓ ——
    // `test_abstract_numbers` 的 `float(7.3).conjugate() == 7.3` 钉住 ✓（参照里实数返回自身 ✓）。
    let handler: NativeFn = match name {
        "is_integer" => float_is_integer_native,
        "as_integer_ratio" => float_as_integer_ratio_native,
        "conjugate" => float_conjugate_native,
        _ => return None,
    };
    let owner = unsafe { NonNull::new_unchecked(ptr) };
    let method_type = instance.hot_type(HotId::BuiltinFunctionOrMethod)
        .expect("引导期已登记");
    let native = instance.alloc(BuiltinFunctionObject::new(
        method_type,
        "float",
        Cell::new(handler),
    ));
    let native_raw = native.into_raw().cast::<Header>();
    // SAFETY: 方法对象要自己那份 self（`OM-16`）。
    unsafe { instance.incref_object(ptr) };
    let bound = instance.alloc(MethodObject::new(
        instance.hot_type(HotId::Method).expect("method 已登记"),
        native_raw,
        owner,
    ));
    Some(bound.into_raw().cast::<Header>())
}

/// `float.conjugate()`（round 87）：实数返回自身 ✓（`numbers.Real` 的抽象接口要它 ✓）。
pub(crate) fn float_conjugate_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let Some(value) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "conjugate() 缺少 self"));
    };
    Ok(instance.retain(value))
}

/// `float.is_integer()` ✓（第 352 轮）：有限且小数部分为 0 ⇒ `True` ✓（`inf`／`nan` ⇒ `False` ✓）。
pub(crate) fn float_is_integer_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let Some(owner) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "is_integer 缺少 self"));
    };
    let Some(value) = instance.float_value(owner) else {
        return Err(instance.raise_builtin_error("TypeError", "is_integer 只接浮点"));
    };
    Ok(instance.new_bool(value.is_finite() && value.fract() == 0.0))
}

/// `float.as_integer_ratio()` ✓（第 352 轮）：**精确**比 ✓（`(0.5).as_integer_ratio()` ⇒ `(1, 2)` ✓）。
///
/// 做法：把尾数逐位左移直到变成整数 ✓（**有限**位 ✓），同时把分母乘 2 的同次数 ✓ ⇒ 精确 ✓。
/// `inf`／`nan` ⇒ `OverflowError`／`ValueError` ✓（照参照：`nan` 报
/// `ValueError: cannot convert NaN to integer ratio` ✓）。
pub(crate) fn float_as_integer_ratio_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let Some(owner) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "as_integer_ratio 缺少 self"));
    };
    let Some(value) = instance.float_value(owner) else {
        return Err(instance.raise_builtin_error("TypeError", "as_integer_ratio 只接浮点"));
    };
    if value.is_nan() {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "cannot convert NaN to integer ratio",
        ));
    }
    if value.is_infinite() {
        return Err(instance.raise_builtin_error(
            "OverflowError",
            "cannot convert Infinity to integer ratio",
        ));
    }
    // **精确整数比（任意精度）** ✓（round 67）：先前用 `f64` 乘 2 再 `as i64` ✗ ⇒
    // 大指数／次正规浮点会**饱和成 `i64::MAX`** ✗（实测 `1e-300.as_integer_ratio()` 给
    // 分母 `9223372036854775807` ✗；`_pydecimal.Decimal.from_float` 因此算错哈希 ⇒
    // `test_numeric_tower.test_binary_floats` 红 ✓）。
    // 做法：拆 `f64` 的位（尾数整数 ＋ 2 的指数），约掉尾数的 2 因子，再用 `BigInt` 拼 ✓。
    let bits = value.to_bits();
    let sign = (bits >> 63) & 1 == 1;
    let exponent_bits = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1u64 << 52) - 1);
    let (mut mantissa, mut exponent) = if exponent_bits == 0 {
        // 次正规：0.fraction × 2^-1022 ⇒ fraction × 2^-1074
        (fraction, -1074i32)
    } else {
        (fraction | (1u64 << 52), exponent_bits - 1075)
    };
    if mantissa == 0 {
        let zero = instance.new_int(0);
        let one = instance.new_int(1);
        return Ok(instance.new_tuple(vec![zero, one]));
    }
    while mantissa & 1 == 0 {
        mantissa >>= 1;
        exponent += 1;
    }
    let mut numerator = crate::bigint::BigInt::from_u64(mantissa);
    let mut denominator = crate::bigint::BigInt::from_u64(1);
    if exponent >= 0 {
        numerator = numerator.mul(&crate::bigint::BigInt::from_u64(2).pow_u32(exponent as u32));
    } else {
        denominator = denominator.mul(&crate::bigint::BigInt::from_u64(2).pow_u32((-exponent) as u32));
    }
    if sign {
        numerator = numerator.neg();
    }
    let numerator = instance
        .new_int_value(crate::bigint::IntValue::from_big(numerator));
    let denominator = instance
        .new_int_value(crate::bigint::IntValue::from_big(denominator));
    Ok(instance.new_tuple(vec![numerator, denominator]))
}

/// **`float.fromhex(str)` 的类型级入口**（第 406 轮 ✓）：`_pylong.py:260` 导入期就用
/// `float.fromhex('0x1.a934f0979a371p-2')` ✓。
///
/// 语法照参照：`[+-] (0x)? 十六进制数字 [. 十六进制数字] [p[+-]十进制指数]`，也收
/// `inf`／`infinity`／`nan`（大小写不敏感 ✓）；空白两端可去 ✓。
pub(crate) fn float_fromhex_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let Some(source) = args.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "float.fromhex() takes exactly one argument (0 given)",
        ));
    };
    let text = if let Some(text) = instance.text_of(*source) {
        text.to_owned()
    } else if let Some(bytes) = instance.bytes_value(*source) {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "fromhex() argument must be str, not other",
        ));
    };
    let Some(value) = parse_hex_float(&text) else {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "invalid hexadecimal floating-point string",
        ));
    };
    Ok(instance.new_float(value))
}

/// 解析十六进制浮点串（`float.fromhex` 的实现）。
///
/// 做法：尾数用 `u128` 累积（≤ 32 个十六进制位 ⇒ 精确），再乘 `2^(p - 4×小数位)`（2 的幂
/// 缩放**不引入舍入** ✓ ⇒ 与参照的"正确舍入"一致 ✓）；更长的尾数退化为**逐步 f64 累积**
/// （如实登记的近似 ✗，实际语料里没有）。
fn parse_hex_float(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    let (negative, rest) = match trimmed.as_bytes().first() {
        Some(b'-') => (true, &trimmed[1..]),
        Some(b'+') => (false, &trimmed[1..]),
        _ => (false, trimmed),
    };
    let lower = rest.to_ascii_lowercase();
    if lower == "inf" || lower == "infinity" {
        return Some(if negative { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    if lower == "nan" {
        return Some(if negative { -f64::NAN } else { f64::NAN });
    }
    let rest = if let Some(stripped) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        stripped
    } else {
        rest
    };
    let (mantissa_text, exponent_text) = match rest.find(['p', 'P']) {
        Some(index) => (&rest[..index], Some(&rest[index + 1..])),
        None => (rest, None),
    };
    let (integer_text, fraction_text) = match mantissa_text.split_once('.') {
        Some((integer, fraction)) => (integer, fraction),
        None => (mantissa_text, ""),
    };
    if integer_text.is_empty() && fraction_text.is_empty() {
        return None;
    }
    if !integer_text.bytes().all(|byte| byte.is_ascii_hexdigit())
        || !fraction_text.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    // 指数：十进制、可带符号；缺省 0
    let mut exponent: i64 = 0;
    if let Some(text) = exponent_text {
        if text.is_empty() {
            return None;
        }
        exponent = text.parse().ok()?;
    }
    // 尾数：整数部分 ＋ 小数部分（去掉前导零，便于判断长度）
    let digits: String = format!("{integer_text}{fraction_text}");
    let significant = digits.trim_start_matches('0');
    let mut value = 0.0f64;
    if significant.len() <= 32 {
        let mut accumulator: u128 = 0;
        for character in significant.chars() {
            accumulator = accumulator.checked_mul(16)? + u128::from(character.to_digit(16)?);
        }
        value = accumulator as f64;
    } else {
        for character in significant.chars() {
            value = value * 16.0 + f64::from(character.to_digit(16)?);
        }
    }
    // 2 的幂缩放：`2^(exponent - 4×fraction_len)`
    let binary_exponent = exponent - 4 * i64::try_from(fraction_text.len()).ok()?;
    if binary_exponent > 1100 {
        return Some(f64::INFINITY.copysign(if negative { -1.0 } else { 1.0 }));
    }
    if binary_exponent < -1200 {
        return Some(f64::from_bits(0).copysign(if negative { -1.0 } else { 1.0 }));
    }
    value *= 2.0f64.powi(binary_exponent as i32);
    Some(if negative { -value } else { value })
}

/// `float()`：`0.0`；`float(<整数>)`：**正确舍入**到最近的 double（溢出报 `OverflowError`，
/// 消息照实测 `int too large to convert to float`）；`float(<浮点>)`：原值。
///
/// **未接线**：`float('<串>')`（参照会解析十进制／`inf`／`nan`）与多实参形态——都如实报未实现，
/// **不手写**参照的消息（那条消息得先实测，归构造函数的夹具）。
pub unsafe fn float_new(
    class: NonNull<crate::TypeObject>,
    args: &[NonNull<Header>],
    instance: &Instance,
) -> Result<NonNull<Header>, crate::ExecError> {
    let value = match args {
        [] => 0.0,
        [only] => {
            if let Some(integer) = instance.int_of(*only) {
                let wide = integer.to_bigint();
                let number = wide.to_f64();
                if number.is_infinite() && !wide.is_zero() {
                    return Err(instance.raise_builtin_error(
                        "OverflowError",
                        "int too large to convert to float",
                    ));
                }
                number
            } else if let Some(number) = instance.float_value(*only) {
                number
            }
            // **`float(字符串)`** ✓（第 695 轮接线 ✗）：`json` 一族靠它 ✓（先前报
            // "float_new：这个实参形态还没接线（字符串解析等）" ✗）。口径照参照实测 ✓：
            // 前后空白去掉 ✓；`inf`／`infinity`／`nan` 及其带符号形式 ✓；其余交给 Rust 的 `f64` 解析 ✓
            // （它与 CPython 一样认 `1e3`／`.5`／`5.` ✓）；解析不了 ⇒ `ValueError` ✓（消息照参照 ✓）。
            else if let Some(text) = instance.text_of(*only) {
                let trimmed = text.trim();
                let lowered = trimmed.to_ascii_lowercase();
                let (negative, body) = match lowered.strip_prefix('-') {
                    Some(rest) => (true, rest),
                    None => (false, lowered.strip_prefix('+').unwrap_or(&lowered)),
                };
                let number = match body {
                    "inf" | "infinity" => f64::INFINITY,
                    "nan" => f64::NAN,
                    // **解析去掉符号后的 `body`**（round 113 真 bug 修 ✗）：先前解析 `trimmed`（还带 `-`）
                    // 之后再按 `negative` 取负 ⇒ `float('-1.0')` 变 **1.0** ✗（`float(' -1.0')` 同样 ✗）。
                    // `test_optparse` 的 `nargs` 负坐标用例直接钉住 ✓。
                    _ => match body.parse::<f64>() {
                        Ok(number) => number,
                        Err(_) => {
                            return Err(instance.raise_builtin_error(
                                "ValueError",
                                &format!("could not convert string to float: '{trimmed}'"),
                            ));
                        }
                    },
                };
                if negative { -number } else { number }
            } else if instance.complex_value(*only).is_some() {
                // **`float(复数)`** ✓（task-30／P3-34）：参照**拒绝**（复数不是实数）⇒ 逐字实测文案 ✓
                // （`float() argument must be a string or a real number, not 'complex'` ✓）。
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    "float() argument must be a string or a real number, not 'complex'",
                ));
            } else if let Some(method) =
                crate::executor::attribute::attribute_optional(instance, *only, "__float__")
                    .ok()
                    .flatten()
            {
                // **`float(obj)` 走 `__float__`** ✓（round 66）：`numbers.Rational.__float__` 之类
                // 是纯 Python 方法（`fractions.Fraction` 继承它 ✓）；先前只认内建数字类型 ✗。
                let outcome = crate::executor::call::call_value(instance, method, &[], &[]);
                unsafe { instance.release_object(method.as_ptr()) };
                let result = outcome?;
                let Some(number) = instance.float_value(result) else {
                    let kind = instance.type_name(instance.type_of(result)).to_owned();
                    unsafe { instance.release_object(result.as_ptr()) };
                    return Err(instance.raise_builtin_error(
                        "TypeError",
                        &format!("__float__ returned non-float (type {kind})"),
                    ));
                };
                unsafe { instance.release_object(result.as_ptr()) };
                number
            } else if let Some(bytes) = instance.bytes_like_value(*only) {
                // **`float(b'1.5')`**（参照也收 bytes／bytearray ✓；解析口径同字符串 ✓）。
                let text = String::from_utf8_lossy(&bytes).into_owned();
                let trimmed = text.trim();
                let lowered = trimmed.to_ascii_lowercase();
                let (negative, body) = match lowered.strip_prefix('-') {
                    Some(rest) => (true, rest),
                    None => (false, lowered.strip_prefix('+').unwrap_or(&lowered)),
                };
                let number = match body {
                    "inf" | "infinity" => f64::INFINITY,
                    "nan" => f64::NAN,
                    _ => match body.parse::<f64>() {
                        Ok(number) => number,
                        Err(_) => {
                            return Err(instance.raise_builtin_error(
                                "ValueError",
                                &format!("could not convert string to float: {trimmed}"),
                            ));
                        }
                    },
                };
                if negative { -number } else { number }
            } else {
                // **其余实参形态 ⇒ 参照的 `TypeError`**（round 131 真缺口）：先前落"未接线" ✗ ⇒
                // `float(None)` 一类把整个套件 abort 掉（`test_statistics` 实测 type=NoneType ✓）。
                let kind = instance.type_name(instance.type_of(*only));
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!(
                        "float() argument must be a string or a real number, not '{kind}'"
                    ),
                ));
            }
        }
        _ => {
            return Err(crate::ExecError::Unsupported {
                opcode: 0,
                what: "float_new：多实参形态还没接线",
            })
        }
    };
    Ok(
        instance
            .alloc(FloatObject::new(class, value))
            .into_raw()
            .cast::<Header>(),
    )
}

/// 浮点的 `repr`：Rust 的 `{:?}` 已是"最短往返"，但指数写法与特殊值要和参照实现对齐
/// （实测：`1e+16`、`inf`、`nan`）。
pub(crate) fn float_repr_text(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_owned();
    }
    let text = format!("{value:?}");
    // Rust：`1e16`；参照实现：`1e+16`（指数带符号）
    match text.split_once('e') {
        Some((mantissa, exponent)) if !exponent.starts_with('-') && !exponent.starts_with('+') => {
            format!("{mantissa}e+{exponent}")
        }
        _ => text,
    }
}

/// `float` 的 `repr`。
pub unsafe fn float_repr(ptr: *mut Header, _instance: &Instance) -> Result<String, ExecError> {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<FloatObject>() };
    Ok(float_repr_text(object.value))
}
