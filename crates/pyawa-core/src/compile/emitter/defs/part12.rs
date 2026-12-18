// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 把类体单元里那个 `__annotate__` 嵌套单元标成 **`CO_NESTED`**（泛型类的外壳是函数 ✓；
/// 参照实测 `class C[T]: x: T` 的注解单元 flags ＝ 0x13 ✓，非泛型类仍是 0x3 ✓）。
pub(crate) fn force_nested_annotate(unit: &mut CompiledUnit) {
    for constant in unit.constants.iter_mut() {
        if let Constant::Code(inner) = constant {
            if inner.name == "__annotate__" {
                inner.flags |= 0x10;
            }
        }
    }
}


