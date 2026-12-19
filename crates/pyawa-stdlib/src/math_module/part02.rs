// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`math.prod(iterable, *, start=1)`**（round 225）：`collections.Counter.elements` 的 doctest
/// 要 `math.prod(counter.elements())` ✓（`test_collections` 的 `elements` ✓）。整数用任意精度核心
/// （走 `arithmetic_public` 的 `"*"` ✓，与 `sum` 同族口径 ✓）。
pub(crate) fn prod_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(iterable) = args.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "prod() takes at least 1 argument (0 given)",
        ));
    };
    let mut start = instance.new_int(1);
    for (name, value) in kwargs {
        match instance.text_of(*name).unwrap_or_default() {
            "start" => {
                instance.release(start);
                instance.retain(*value);
                start = *value;
            }
            other => {
                instance.release(start);
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("prod() got an unexpected keyword argument '{other}'"),
                ));
            }
        }
    }
    let iterator = instance.iter_object(*iterable)?;
    let mut product = start;
    loop {
        match instance.advance_iterator(iterator) {
            Ok(Some(value)) => {
                let outcome = pyawa_core::executor::arithmetic::arithmetic_public(
                    instance,
                    product,
                    value,
                    "*",
                    0,
                );
                instance.release(value);
                instance.release(product);
                match outcome {
                    Ok(result) => product = result,
                    Err(error) => {
                        instance.release(iterator);
                        return Err(error);
                    }
                }
            }
            Ok(None) => break,
            Err(error) => {
                instance.release(iterator);
                instance.release(product);
                return Err(error);
            }
        }
    }
    instance.release(iterator);
    Ok(product)
}

/// **`math.erfc(x)`**（第 406 轮 ✓）：`statistics.py:141` 导入期就要这个名字 ✓
/// （运行时 `_normal_dist_inv_cdf` 用它 ✓）。
///
/// **如实登记的偏差** ✗：Rust `std` 没有 `erfc` ⇒ 这里用 **Abramowitz–Stegun 7.1.26**
/// 的有理逼近（`|误差| < 1.5e-7` ✓）；参照是 libm 的正确舍入实现 ✗ ⇒ 末几位可能不同 ✓。
/// 只作"统计模块能 import／常见输入有值"用 ✓。
pub(crate) fn erfc_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(value) = args.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "erfc() takes exactly one argument (0 given)",
        ));
    };
    let number = real_argument(instance, *value)?;
    Ok(instance.new_float(erfc_approx(number)))
}

/// `erfc(x)` 的有理逼近（A&S 7.1.26；`|误差| < 1.5e-7`）。
pub(crate) fn erfc_approx(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.5 * z);
    let poly = -z * z - 1.26551223
        + t * (1.00002368
            + t * (0.37409196
                + t * (0.09678418
                    + t * (-0.18628806
                        + t * (0.27886807
                            + t * (-1.13520398
                                + t * (1.48851587
                                    + t * (-0.82215223 + t * 0.17087277))))))));
    let value = t * (-poly).exp();
    if x < 0.0 {
        2.0 - value
    } else {
        value
    }
}

/// **`math.sumprod(p, q)`**（第 406 轮 ✓，3.12+）：`Σ p[i]*q[i]`；长度不等 ⇒
/// `ValueError: Inputs are not the same length`（照参照实测口径 ✓）。
pub(crate) fn sumprod_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if args.len() != 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("sumprod() takes exactly 2 arguments ({} given)", args.len()),
        ));
    }
    // **迭代器协议**（round 134 重试）：`statistics.py:682` 的
    // `sumprod((xi - xbar for xi in x), (yi - ybar for yi in y))` ✓。
    let left_iterator = instance.iter_object(args[0])?;
    let right_iterator = instance.iter_object(args[1])?;
    let mut total = 0.0f64;
    loop {
        let left = match instance.advance_iterator(left_iterator) {
            Ok(value) => value,
            Err(error) => {
                instance.release(left_iterator);
                instance.release(right_iterator);
                return Err(error);
            }
        };
        let right = match instance.advance_iterator(right_iterator) {
            Ok(value) => value,
            Err(error) => {
                if let Some(left) = left {
                    instance.release(left);
                }
                instance.release(left_iterator);
                instance.release(right_iterator);
                return Err(error);
            }
        };
        let (Some(left_value), Some(right_value)) = (left, right) else {
            if let Some(left) = left {
                instance.release(left);
            }
            if let Some(right) = right {
                instance.release(right);
            }
            // **两个迭代器只在"循环出口/错误出口"释放一次**（round 134 真双放修 ✗）：先前这里先释放、
            // `break` 后又走到循环后的释放 ⇒ 同一迭代器被放两次（`PYAWA_DANGLING=1` 实测悬垂 ✓）。
            if left.is_none() && right.is_none() {
                break;
            }
            instance.release(left_iterator);
            instance.release(right_iterator);
            return Err(instance.raise_builtin_error(
                "ValueError",
                "Inputs are not the same length",
            ));
        };
        let left_number = real_argument(instance, left_value);
        let right_number = real_argument(instance, right_value);
        instance.release(left_value);
        instance.release(right_value);
        match (left_number, right_number) {
            (Ok(left_number), Ok(right_number)) => total += left_number * right_number,
            (Err(error), _) | (_, Err(error)) => {
                instance.release(left_iterator);
                instance.release(right_iterator);
                return Err(error);
            }
        }
    }
    instance.release(left_iterator);
    instance.release(right_iterator);
    Ok(instance.new_float(total))
}

/// 建 `math` 模块的命名空间（**新引用** 的 `dict`）。
pub fn build(instance: &Instance) -> NonNull<Header> {
    let namespace = instance.new_dict();
    let natives: &[(&str, NativeFn)] = &[
        ("sqrt", sqrt_native as NativeFn),
        ("exp", exp_native as NativeFn),
        ("expm1", expm1_native as NativeFn),
        ("log", log_native as NativeFn),
        ("log2", log2_native as NativeFn),
        ("log10", log10_native as NativeFn),
        ("log1p", log1p_native as NativeFn),
        ("sin", sin_native as NativeFn),
        ("cos", cos_native as NativeFn),
        ("tan", tan_native as NativeFn),
        ("asin", asin_native as NativeFn),
        ("acos", acos_native as NativeFn),
        ("atan", atan_native as NativeFn),
        ("atan2", atan2_native as NativeFn),
        ("sinh", sinh_native as NativeFn),
        ("cosh", cosh_native as NativeFn),
        ("tanh", tanh_native as NativeFn),
        ("fabs", fabs_native as NativeFn),
        ("cbrt", cbrt_native as NativeFn),
        ("lgamma", lgamma_native as NativeFn),
        ("degrees", degrees_native as NativeFn),
        ("radians", radians_native as NativeFn),
        ("floor", floor_native as NativeFn),
        ("ceil", ceil_native as NativeFn),
        ("trunc", trunc_native as NativeFn),
        ("pow", pow_native as NativeFn),
        ("fmod", fmod_native as NativeFn),
        ("copysign", copysign_native as NativeFn),
        ("hypot", hypot_native as NativeFn),
        ("gcd", gcd_native as NativeFn),
        ("lcm", lcm_native as NativeFn),
        ("isqrt", isqrt_native as NativeFn),
        ("factorial", factorial_native as NativeFn),
        ("isnan", isnan_native as NativeFn),
        ("isinf", isinf_native as NativeFn),
        ("isfinite", isfinite_native as NativeFn),
        ("fsum", fsum_native as NativeFn),
        ("modf", modf_native as NativeFn),
        ("erfc", erfc_native as NativeFn),
        ("sumprod", sumprod_native as NativeFn),
        ("prod", prod_native as NativeFn),
        // **P3-38 S3e-2**（task-65）：`test_math` 导入期/用例要 `isclose`／`nextafter` ✓
        ("isclose", isclose_native as NativeFn),
        ("nextafter", nextafter_native as NativeFn),
    ];
    for (name, handler) in natives {
        let native = make_native(instance, name, *handler);
        instance.dict_set(namespace, name, native);
    }
    // **常量** ✓（参照实测：`math.pi == 3.141592653589793` ✓ 等 ✓）
    for (name, value) in [
        ("pi", std::f64::consts::PI),
        ("e", std::f64::consts::E),
        ("tau", std::f64::consts::TAU),
        ("inf", f64::INFINITY),
        ("nan", f64::NAN),
    ] {
        let float = instance.new_float(value);
        instance.dict_set(namespace, name, float);
    }
    let module_name = instance.new_str(NAME);
    instance.dict_set(namespace, "__name__", module_name);
    let doc = instance.new_str(DOC);
    instance.dict_set(namespace, "__doc__", doc);
    namespace
}
