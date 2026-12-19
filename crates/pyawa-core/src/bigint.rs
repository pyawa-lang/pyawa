// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **任意精度整数**（`TS-45`／`P1-11`）的**纯算术核心**。
//!
//! 与对象模型**解耦**：这里的入参出参都是 Rust 值，验收靠 `tests/bigint.rs` 的参照夹具
//! （`tests/fixture-int-3.14.json`，由 `tools/gen_int_fixture.py` 在参照实现上**现场实测**导出）。
//! 接线（`int` 载荷、`BINARY_OP`、比较、`hash`、`repr`／`str` 的 4300 位上限、与 `float` 互转）
//! 随后逐笔做——本模块只提供**算法与不变量**。
//!
//! 口径（都对着夹具钉住，不是猜的）：
//!
//! - **`//` 是 floor、`%` 取除数的符号**（实测 `-7 // 2 == -4`、`7 % -2 == -1`）。
//!   Rust 的 `div_euclid`／`rem_euclid` 在**负除数**上与参照不一致 ⇒ 本模块不借它们。
//! - **`hash`**：`sign × (|x| mod (2^61-1))`，结果 `-1` 改判 `-2`（实测 13 条，含
//!   `hash(2**100) == 549755813888` 与 `i64::MAX`／`i64::MIN`）。
//! - `to_decimal` **不设位数上限**：上限（默认 4300）是调用点的策略（`TS-45` ①），
//!   调用方拿到字符串再按 `len()` 判——本模块提供数字，不替策略做决定。
//! - `to_f64` 溢出给 `±inf`（**不 panic**）：参照在 `float(huge)` 上抛 `OverflowError:
//!   int too large to convert to float`，映射是调用点的事。
//!
//! 内部表示：`limbs` 是 **2^32 进制的小端**，已规范化（无前导零；零 ⇒ 空表且 `negative == false`）。

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_and_round_trip() {
        assert_eq!(BigInt::from_i64(0).to_decimal(), "0");
        assert_eq!(BigInt::from_i64(-1).to_decimal(), "-1");
        for value in [i64::MIN, i64::MAX, -1, 0, 1, 256, 257, -5] {
            let big = BigInt::from_i64(value);
            assert_eq!(big.to_i64(), Some(value), "{value}");
            assert_eq!(BigInt::from_decimal(&big.to_decimal()).as_ref(), Some(&big), "{value}");
        }
        assert_eq!(BigInt::from_decimal(""), None);
        assert_eq!(BigInt::from_decimal("+"), None);
        assert_eq!(BigInt::from_decimal("12a"), None);
        assert!(BigInt::from_decimal("-0").expect("可解析").is_zero());
    }

    #[test]
    fn floor_division_and_modulo_follow_the_divisor_sign() {
        let cases = [
            (-7i64, 2i64, -4i64, 1i64),
            (7, -2, -4, -1),
            (-7, -2, 3, -1),
            (7, 2, 3, 1),
        ];
        for (a, b, quotient, remainder) in cases {
            let (q, r) = BigInt::from_i64(a)
                .divmod_floor(&BigInt::from_i64(b))
                .expect("非零除数");
            assert_eq!(q.to_i64(), Some(quotient), "{a} // {b}");
            assert_eq!(r.to_i64(), Some(remainder), "{a} % {b}");
        }
        assert!(BigInt::from_i64(1).divmod_floor(&BigInt::zero()).is_none());
    }
}
mod integer;
pub use integer::*;
