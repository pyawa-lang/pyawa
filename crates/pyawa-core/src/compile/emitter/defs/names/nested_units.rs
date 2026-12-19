// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 一个单元里**所有嵌套 code 常量**的 `co_names`（含自身 ✓）—— 用来发现"方法体里引用的类型参数"
/// （那句名字落在方法单元自己的 `co_names` 里 ✗，类体的 `co_names` 看不到 ✗）。
pub(crate) fn nested_unit_names(unit: &CompiledUnit) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    collect_nested_unit_names(unit, &mut out);
    out
}

pub(crate) fn collect_nested_unit_names(unit: &CompiledUnit, out: &mut Vec<String>) {
    for name in &unit.names {
        if !out.iter().any(|item| item == name) {
            out.push(name.clone());
        }
    }
    for constant in &unit.constants {
        if let Constant::Code(inner) = constant {
            collect_nested_unit_names(inner, out);
        }
    }
}

