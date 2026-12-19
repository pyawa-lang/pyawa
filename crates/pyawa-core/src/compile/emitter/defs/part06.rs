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

