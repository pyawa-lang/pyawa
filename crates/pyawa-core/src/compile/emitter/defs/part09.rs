// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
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

