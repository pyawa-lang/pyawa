// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 注解（**两种来源**）里引用了哪些名字（task-42）：类型标签走 `collect_constant_names`，
/// 表达式走 `symbols::collect_names_in_expression` ✓。
pub(crate) fn collect_annotation_names(annotation: &AnnotationSource, out: &mut Vec<String>) {
    match annotation {
        AnnotationSource::Expression(expression) => {
            super::symbols::collect_names_in_expression(expression, out)
        }
        AnnotationSource::Type(label) => collect_constant_names(label, out),
    }
}

