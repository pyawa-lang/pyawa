// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 类体里的**注解声明**引用了哪些名字（递归进块体 ✓，**不进**嵌套 `class`／`def` ✓ ——
/// 那两层各自有自己的注解单元 ✓）。
pub(crate) fn collect_class_annotation_names(body: &[Statement], out: &mut Vec<String>) {
    for statement in body {
        match statement {
            Statement::Annotation { annotation, .. } => match annotation {
                AnnotationSource::Expression(expression) => {
                    super::symbols::collect_names_in_expression(expression, out)
                }
                // `TS-47`：`Type` 源是编译期标签 —— 名字在 `Constant` 里（没有表达式可走）。
                AnnotationSource::Type(label) => collect_constant_names(label, out),
            },
            Statement::If {
                then_body,
                else_body,
                ..
            } => {
                collect_class_annotation_names(then_body, out);
                collect_class_annotation_names(else_body, out);
            }
            Statement::While { body, else_body, .. } => {
                collect_class_annotation_names(body, out);
                collect_class_annotation_names(else_body, out);
            }
            Statement::For { body, else_body, .. } => {
                collect_class_annotation_names(body, out);
                collect_class_annotation_names(else_body, out);
            }
            Statement::With { body, .. } => collect_class_annotation_names(body, out),
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                collect_class_annotation_names(body, out);
                for handler in handlers {
                    collect_class_annotation_names(&handler.body, out);
                }
                collect_class_annotation_names(else_body, out);
                collect_class_annotation_names(finally_body, out);
            }
            Statement::Match { cases, .. } => {
                for case in cases {
                    collect_class_annotation_names(&case.body, out);
                }
            }
            _ => {}
        }
    }
}

