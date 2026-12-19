// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 外壳里某个 cell 名的槽（`.type_params` 或类型参数 ⇒ `nlocals ＋ cellvars 序号` ✓）。
pub(crate) fn shell_cell_slot(unit: &CompiledUnit, name: &str) -> usize {
    let index = unit
        .cellvars
        .iter()
        .position(|item| item == name)
        .expect("闭包名必在 cellvars 里");
    unit.nlocals + index
}

