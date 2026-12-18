// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 解包目标里**最后一个叶子**的跨度（嵌套组取组内最后一个 ✓）：赋值语句的收尾位点用它
/// （参照实测：`(a, b), (c, d) = …` 的隐式 `RETURN_VALUE` 位点是 `d` 那段 ✓）。
pub(crate) fn assign_target_leaf_span(target: &Expression) -> Span {
    match target {
        Expression::TupleLiteral(items, _) | Expression::List(items, _) => items
            .last()
            .map(assign_target_leaf_span)
            .unwrap_or_else(|| target.span()),
        Expression::Starred(inner, _) => assign_target_leaf_span(inner),
        other => other.span(),
    }
}

