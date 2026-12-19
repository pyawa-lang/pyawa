// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 循环体末尾那条 `if` 会不会**自己发回边**（即 `If` 臂的"反转形态"）——决定循环臂是否让位。
///
/// **`P3-41` 真 bug 修 ✗**：先前判据只看语法（"末尾是无 `else` 的 `if` 且体终止"）⇒ 让位 ✗；
/// 但**前面的 `try`／`with` 会把余部分别重放**（`emit_rest_and_tail`），重放块里 `loop_last_if`
/// 不成立 ⇒ 末尾 `if` 走**非反转**形态、**不回发**回边 ✗ ⇒ 整段没有回边 ⇒ 第二圈
/// `FOR_ITER` 弹空栈（`帧操作失败：StackUnderflow` ✗）。⇒ 只有"末尾 `if` 会被**直接**发出"
/// 时才让位 ✓（体内末尾之外的语句里出现 `Try`／`With` 就意味着它会走重放路径 ✓）。
///
/// 实测原形：`Lib/unittest/case.py::assertSequenceEqual`（任何**列表**断言失败都会中止
/// 整个官方测试文件 ✗）；最小复现 `target/recon/p341/r/r2.py` ✓。
pub(crate) fn tail_if_owns_back_edge(body: &[Statement]) -> bool {
    !body
        .iter()
        .take(body.len().saturating_sub(1))
        .any(|statement| matches!(statement, Statement::Try { .. } | Statement::With { .. }))
        && body.last().is_some_and(|statement| match statement {
            Statement::If {
                then_body,
                else_body,
                ..
            } => else_body.is_empty() && block_terminates(then_body),
            _ => false,
        })
}
