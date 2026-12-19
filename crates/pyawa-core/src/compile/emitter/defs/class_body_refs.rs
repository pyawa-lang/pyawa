// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 类体里嵌套 `def` 的**注解**引用了这些名字（PEP 695 的两层闭包 ⇒ 这些类型参数要成为**两层**
/// 自由变量 ✓：类体捕获它们、方法注解单元再从类体捕获 ✓）。
///
/// 只扫 `def` 的**注解** ✓ —— 方法**体**里的引用由 `nested_unit_names` 那一遍收 ✓
/// （方法体的 `LOAD_GLOBAL` 落在方法单元自己的 `co_names` 里 ✗，类体的 `co_names` 看不到 ✗）。
pub(crate) fn class_body_def_references_params(body: &[Statement], params: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    collect_class_body_def_param_refs(body, params, &mut out);
    out
}

pub(crate) fn collect_class_body_def_param_refs(body: &[Statement], params: &[String], out: &mut Vec<String>) {
    let push = |name: &String, out: &mut Vec<String>| {
        if params.iter().any(|param| param == name) && !out.iter().any(|item| item == name) {
            out.push(name.clone());
        }
    };
    for statement in body {
        match statement {
            Statement::Def {
                parameters,
                kwonly,
                returns,
                body,
                ..
            } => {
                let mut names: Vec<String> = Vec::new();
                for parameter in parameters.iter().chain(kwonly.iter()) {
                    if let Some(annotation) = parameter.annotation.as_ref() {
                        collect_annotation_names(annotation, &mut names);
                    }
                }
                if let Some(annotation) = returns.as_ref() {
                    collect_annotation_names(annotation, &mut names);
                }
                for name in &names {
                    push(name, out);
                }
                collect_class_body_def_param_refs(body, params, out);
            }
            Statement::If {
                then_body,
                else_body,
                ..
            } => {
                collect_class_body_def_param_refs(then_body, params, out);
                collect_class_body_def_param_refs(else_body, params, out);
            }
            Statement::While { body, else_body, .. }
            | Statement::For { body, else_body, .. } => {
                collect_class_body_def_param_refs(body, params, out);
                collect_class_body_def_param_refs(else_body, params, out);
            }
            Statement::With { body, .. } => {
                collect_class_body_def_param_refs(body, params, out);
            }
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                ..
            } => {
                collect_class_body_def_param_refs(body, params, out);
                collect_class_body_def_param_refs(else_body, params, out);
                collect_class_body_def_param_refs(finally_body, params, out);
                for handler in handlers {
                    collect_class_body_def_param_refs(&handler.body, params, out);
                }
            }
            Statement::Match { cases, .. } => {
                for case in cases {
                    collect_class_body_def_param_refs(&case.body, params, out);
                }
            }
            _ => {}
        }
    }
}

