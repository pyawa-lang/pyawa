// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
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

