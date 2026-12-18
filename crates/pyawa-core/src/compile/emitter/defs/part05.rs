// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **一个单元里"按全局／命名空间读"的名字** ✓（`LOAD_GLOBAL`／`LOAD_NAME` 的 oparg ✓）——
/// 闭包分析只能用它，**不能**用 `unit.names` ✗：`co_names` 把**属性名**（`LOAD_ATTR`）也收在同表 ✓
/// ⇒ `f.name` 里的 `name` 会被误当"自由变量" ✓（task-25 ④ 实测：`Lib/dataclasses.py` 的
/// `_process_class` 有局部 `name` ＋ 生成器表达式里的 `field.name` ⇒ 误判 ⇒ panic ✓）。
pub(crate) fn global_load_names(unit: &CompiledUnit) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut offset = 0usize;
    let mut extended: u32 = 0;
    let push = |index: usize, out: &mut Vec<String>| {
        if let Some(text) = unit.names.get(index) {
            if !out.iter().any(|item| item == text) {
                out.push(text.clone());
            }
        }
    };
    while offset + 1 < unit.code.len() {
        let opcode = u16::from(unit.code[offset]);
        let arg = u32::from(unit.code[offset + 1]);
        let merged = arg | (extended << 8);
        match opcode::opname(opcode) {
            Some("LOAD_GLOBAL") => push((merged >> 1) as usize, &mut out),
            Some("LOAD_NAME") => push(merged as usize, &mut out),
            _ => {}
        }
        extended = if opcode::opname(opcode) == Some("EXTENDED_ARG") {
            merged
        } else {
            0
        };
        offset += 2 + 2 * opcode::inline_cache_entries(opcode) as usize;
    }
    out
}

