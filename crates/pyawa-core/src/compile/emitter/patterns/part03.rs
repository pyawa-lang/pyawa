// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 推导式目标 ⇒ `for` 目标（生成器表达式那条要把它塞进一个临时 `Statement::For` ✓）。
pub(crate) fn comprehension_target_as_for_target(target: &ComprehensionTarget) -> ForTarget {
    match target {
        ComprehensionTarget::Name(name, span) => ForTarget::Name(name.clone(), *span),
        ComprehensionTarget::Group(items, span) => ForTarget::Group(
            items
                .iter()
                .map(comprehension_target_as_for_target)
                .collect(),
            *span,
        ),
        // **属性／下标目标**（task-45 ✓）：直接映射到 `ForTarget` 的同名形态（发射同口径 ✓）。
        ComprehensionTarget::Attribute(object, name, span) => {
            ForTarget::Attribute(Box::new(object.clone()), name.clone(), *span)
        }
        ComprehensionTarget::Subscript(object, key, span) => {
            ForTarget::Subscript(Box::new(object.clone()), Box::new(key.clone()), *span)
        }
        // **星号项**（task-59 ✓）：`for` 语句那条路的同形目标（生成器表达式用 ✓）。
        ComprehensionTarget::Starred(inner, span) => ForTarget::Starred(
            Box::new(comprehension_target_as_for_target(inner)),
            *span,
        ),
    }
}

