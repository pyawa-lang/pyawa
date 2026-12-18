// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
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

