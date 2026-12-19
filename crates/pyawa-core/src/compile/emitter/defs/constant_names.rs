// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 注解常量里引用了哪些名字（递归；`out` 去重、保持首次出现序 ✓）。
pub(crate) fn collect_constant_names(annotation: &Constant, out: &mut Vec<String>) {
    let push = |name: &String, out: &mut Vec<String>| {
        if !out.iter().any(|item| item == name) {
            out.push(name.clone());
        }
    };
    match annotation {
        Constant::Type(name) | Constant::Str(name) => push(name, out),
        Constant::AnnSubscript { base, arguments } => {
            collect_constant_names(base, out);
            for argument in arguments {
                collect_constant_names(argument, out);
            }
        }
        Constant::AnnUnion { left, right } => {
            collect_constant_names(left, out);
            collect_constant_names(right, out);
        }
        Constant::AnnList(items) => {
            for item in items {
                collect_constant_names(item, out);
            }
        }
        Constant::AnnAttribute { base, .. } => collect_constant_names(base, out),
        Constant::Tuple(items) => {
            for item in items {
                collect_constant_names(item, out);
            }
        }
        _ => {}
    }
}

