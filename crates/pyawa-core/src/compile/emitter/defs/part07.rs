// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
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

