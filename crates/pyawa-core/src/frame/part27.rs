// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
/// **当前码元指针 → 所在指令的首选行号**（位置表首项 ✓）。
///
/// 码元指针的单位是**码元**（`BC-33`：每码元 2 字节），而位置表按**指令**一项 ⇒ 遍历时
/// 要按**内联缓存**占的码元数跨过去（与 `flush_jumps` 的遍历同一口径 ✓）。
pub fn line_at(code: &crate::CodeObject, instruction_pointer: usize) -> Option<u32> {
    let raw = code.code();
    let mut unit = 0usize;
    let mut index = 0usize;
    while index < code.positions().len() {
        if unit == instruction_pointer {
            return code.positions()[index].0;
        }
        if unit > instruction_pointer {
            return None;
        }
        let op = u16::from(*raw.get(unit * 2)?);
        unit += 1 + crate::opcode::inline_cache_entries(op) as usize;
        index += 1;
    }
    None
}

