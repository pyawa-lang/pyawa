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

/// `for` 目标组里**第一个叶子名字**（组／嵌套组递归 ✓）——生成器表达式那条的
/// `Statement::For.target` 字段要用一个**真实的局部名**登记 ✓。
pub(crate) fn first_for_target_name(items: &[ForTarget]) -> Option<(String, Span)> {
    items.iter().find_map(|item| match item {
        ForTarget::Name(name, span) => Some((name.clone(), *span)),
        ForTarget::Group(items, _) => first_for_target_name(items),
        ForTarget::Starred(inner, _) => first_for_target_name(core::slice::from_ref(inner)),
        ForTarget::Attribute(..) | ForTarget::Subscript(..) => None,
    })
}

/// 推导式目标里的名字（按书写顺序，递归 ✓）——保存／还原那几个块用 ✓。
pub(crate) fn collect_comprehension_target_names<'a>(
    target: &'a ComprehensionTarget,
    out: &mut Vec<(&'a str, Span)>,
) {
    match target {
        ComprehensionTarget::Name(name, span) => out.push((name.as_str(), *span)),
        ComprehensionTarget::Group(items, _) => {
            for item in items {
                collect_comprehension_target_names(item, out);
            }
        }
        // **星号项**（task-59 ✓）：内层的名字照常收集（保存/还原顺序按源码序 ✓）。
        ComprehensionTarget::Starred(inner, _) => {
            collect_comprehension_target_names(inner, out);
        }
        // 属性／下标目标**不占名字槽**（不绑定局部 ✓）
        ComprehensionTarget::Attribute(..) | ComprehensionTarget::Subscript(..) => {}
    }
}

/// 一项推导式目标的跨度（`UNPACK_SEQUENCE` 的位点用 ✓）。
pub(crate) fn comprehension_target_span_of(target: &ComprehensionTarget) -> Span {
    match target {
        ComprehensionTarget::Name(_, span)
        | ComprehensionTarget::Group(_, span)
        | ComprehensionTarget::Attribute(_, _, span)
        | ComprehensionTarget::Subscript(_, _, span)
        | ComprehensionTarget::Starred(_, span) => *span,
    }
}

