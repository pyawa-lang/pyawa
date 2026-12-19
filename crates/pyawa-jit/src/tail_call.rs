// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`x = f(); return x` 的尾化**：局部 x 在 RETURN 前只做搬运且函数随即返回，
//! 编译器留下的 `STORE_FAST x; LOAD_FAST x` 可以去掉，使调用成为尾调用。

use pyawa_core::decode::Instruction;
use pyawa_core::opcode::opname;

pub(crate) fn rewrite(instructions: &[Instruction]) -> Option<Vec<Instruction>> {
    let length = instructions.len();
    if length < 4 {
        return None;
    }
    let call = instructions[length - 4];
    let store = instructions[length - 3];
    let load = instructions[length - 2];
    let ret = instructions[length - 1];
    if opname(u16::from(call.opcode)) != Some("CALL")
        || opname(u16::from(store.opcode)) != Some("STORE_FAST")
        || !matches!(
            opname(u16::from(load.opcode)),
            Some("LOAD_FAST" | "LOAD_FAST_BORROW")
        )
        || opname(u16::from(ret.opcode)) != Some("RETURN_VALUE")
        || store.oparg != load.oparg
    {
        return None;
    }
    // 被删掉的两条不能是任何跳转目标（否则块结构会变）。
    let removed = [store.offset, load.offset];
    if instructions.iter().any(|instruction| {
        instruction
            .jump_target()
            .is_some_and(|target| removed.contains(&target))
    }) {
        return None;
    }
    let mut rewritten = Vec::with_capacity(length - 2);
    rewritten.extend_from_slice(&instructions[..length - 3]);
    rewritten.push(ret);
    Some(rewritten)
}
