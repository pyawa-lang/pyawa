// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 外壳里某个类型参数的 **localsplus 槽**（cell ⇒ `nlocals ＋ cellvars 序号` ✓；否则 ＝ varnames 序号 ✓）。
pub(crate) fn shell_type_param_slot(unit: &CompiledUnit, param: &str, referenced: &[String]) -> usize {
    if referenced.iter().any(|item| item == param) {
        // 类外壳的 `cellvars[0]` 是 `.type_params` ⇒ 序号要按 **cellvars 里的真实位置**算 ✓
        //（先前按 `referenced` 序号算 ⇒ 泛型类的 cell 类型参数把值存进 `.type_params` 那一格 ✗）。
        let index = unit
            .cellvars
            .iter()
            .position(|item| item == param)
            .expect("cell 类型参数必在 cellvars 里");
        unit.nlocals + index
    } else {
        unit.varnames
            .iter()
            .position(|item| item == param)
            .expect("类型参数必在 varnames 或 cellvars 里")
    }
}

/// 外壳里某个 cell 名的槽（`.type_params` 或类型参数 ⇒ `nlocals ＋ cellvars 序号` ✓）。
pub(crate) fn shell_cell_slot(unit: &CompiledUnit, name: &str) -> usize {
    let index = unit
        .cellvars
        .iter()
        .position(|item| item == name)
        .expect("闭包名必在 cellvars 里");
    unit.nlocals + index
}

