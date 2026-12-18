// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`for x in values`（精确 list/tuple）改写**：改写成隐藏下标的 while，
//! 容器长度在进帧时由 Rust 侧填进隐藏槽。

use pyawa_core::decode::Instruction;
use pyawa_core::opcode::{get_nb_ops, opcode, opname};
use pyawa_core::CodeObject;

use crate::predicate::BlockReason;

fn op(name: &str) -> u8 {
    opcode(name).expect("指令表必须含该指令") as u8
}

fn make(name: &str, oparg: u32, offset: usize) -> Instruction {
    Instruction {
        offset,
        opcode: op(name),
        oparg,
        size: 1,
    }
}

fn name(instruction: &Instruction) -> Option<&'static str> {
    opname(u16::from(instruction.opcode))
}

fn nb_index(target: &str) -> u32 {
    get_nb_ops()
        .iter()
        .position(|(name, _)| *name == target)
        .expect("nb op 表必须含该运算") as u32
}

fn stores_local(instruction: &Instruction, slot: usize) -> bool {
    match name(instruction) {
        Some("STORE_FAST") => instruction.oparg as usize == slot,
        Some("STORE_FAST_LOAD_FAST") => (instruction.oparg >> 4) as usize == slot,
        Some("STORE_FAST_STORE_FAST") => {
            (instruction.oparg >> 4) as usize == slot || (instruction.oparg & 0x0F) as usize == slot
        }
        _ => false,
    }
}

/// 改写最多一个 `for x in values`。额外局部：`nlocals` = 下标，`nlocals+1` = 长度。
pub(crate) fn rewrite(
    _code: &CodeObject,
    instructions: &[Instruction],
    nlocals: usize,
) -> Result<Option<(Vec<Instruction>, usize, Vec<(usize, usize)>, Vec<usize>)>, BlockReason> {
    let mut found: Option<(usize, usize, usize, usize, usize)> = None;
    for index in 0..instructions.len().saturating_sub(5) {
        let container = instructions[index];
        if !matches!(name(&container), Some("LOAD_FAST" | "LOAD_FAST_BORROW")) {
            continue;
        }
        if name(&instructions[index + 1]) != Some("GET_ITER")
            || name(&instructions[index + 2]) != Some("FOR_ITER")
            || name(&instructions[index + 3]) != Some("STORE_FAST")
        {
            continue;
        }
        if found.is_some() {
            return Err(BlockReason::UnsupportedInstruction);
        }
        found = Some((
            index,
            index + 4,
            instructions[index + 2].offset,
            instructions[index + 2]
                .jump_target()
                .ok_or(BlockReason::Malformed)?,
            instructions[index + 3].oparg as usize,
        ));
    }
    let Some((setup, body_start, for_offset, end_offset, loop_slot)) = found else {
        return Ok(None);
    };
    let container_slot = instructions[setup].oparg as usize;
    if container_slot == loop_slot || container_slot >= nlocals || loop_slot >= nlocals {
        return Err(BlockReason::UnsupportedInstruction);
    }
    let end_index = instructions
        .iter()
        .position(|instruction| instruction.offset == end_offset)
        .ok_or(BlockReason::Malformed)?;
    if name(&instructions[end_index]) != Some("END_FOR")
        || instructions.get(end_index + 1).map(name).flatten() != Some("POP_ITER")
    {
        return Err(BlockReason::UnsupportedInstruction);
    }
    let after_index = end_index + 2;
    let jump_index = (body_start..end_index)
        .rev()
        .find(|index| {
            name(&instructions[*index]) == Some("JUMP_BACKWARD")
                && instructions[*index].jump_target() == Some(for_offset)
        })
        .ok_or(BlockReason::UnsupportedInstruction)?;
    if instructions[..setup]
        .iter()
        .chain(instructions[after_index..].iter())
        .any(|instruction| instruction.jump_target().is_some())
    {
        return Err(BlockReason::UnsupportedInstruction);
    }
    for instruction in &instructions[body_start..jump_index] {
        if stores_local(instruction, container_slot)
            || matches!(name(instruction), Some("FOR_ITER" | "GET_ITER" | "END_FOR" | "POP_ITER"))
        {
            return Err(BlockReason::UnsupportedInstruction);
        }
    }

    // 隐藏槽：下标 h、长度 len。
    let hidden_index = nlocals;
    let hidden_length = nlocals + 1;
    let prefix = &instructions[..setup];
    let body = &instructions[body_start..jump_index];
    let after = &instructions[after_index..];
    let init = prefix.len();
    let head = init + 2;
    let value_start = head + 4;
    let body_start_new = value_start + 4;
    let increment_start = body_start_new + body.len();
    let jump_offset = increment_start + 4;
    let after_start = jump_offset + 1;
    let total = after_start + after.len();
    let mut rewritten = Vec::with_capacity(total);
    for (offset, instruction) in prefix.iter().enumerate() {
        rewritten.push(Instruction {
            offset,
            opcode: instruction.opcode,
            oparg: instruction.oparg,
            size: 1,
        });
    }
    rewritten.push(make("LOAD_SMALL_INT", 0, init));
    rewritten.push(make("STORE_FAST", hidden_index as u32, init + 1));
    rewritten.push(make("LOAD_FAST", hidden_index as u32, head));
    rewritten.push(make("LOAD_FAST", hidden_length as u32, head + 1));
    rewritten.push(make("COMPARE_OP", 18, head + 2));
    let exit_oparg = (after_start - (head + 4)) as u32;
    rewritten.push(make("POP_JUMP_IF_FALSE", exit_oparg, head + 3));
    rewritten.push(make("LOAD_FAST", container_slot as u32, value_start));
    rewritten.push(make("LOAD_FAST", hidden_index as u32, value_start + 1));
    rewritten.push(make("BINARY_OP", nb_index("NB_SUBSCR"), value_start + 2));
    rewritten.push(make("STORE_FAST", loop_slot as u32, value_start + 3));
    let body_old_offsets: Vec<usize> = body.iter().map(|instruction| instruction.offset).collect();
    for (offset, instruction) in body.iter().enumerate() {
        let new_offset = body_start_new + offset;
        if name(instruction) == Some("POP_TOP") {
            let mut previous = offset;
            while previous > 0 && name(&body[previous - 1]) == Some("NOT_TAKEN") {
                previous -= 1;
            }
            let conditional = previous > 0
                && name(&body[previous - 1])
                    .is_some_and(|name| name.starts_with("POP_JUMP_IF_"));
            if !conditional {
                return Err(BlockReason::UnsupportedInstruction);
            }
            let oparg = (after_start - (new_offset + 1)) as u32;
            rewritten.push(make("JUMP_FORWARD", oparg, new_offset));
            continue;
        }
        if let Some(target) = instruction.jump_target() {
            let target_new = if target == for_offset || target == instructions[jump_index].offset {
                increment_start
            } else {
                let Some(position) = body_old_offsets
                    .iter()
                    .position(|candidate| *candidate == target)
                else {
                    return Err(BlockReason::UnsupportedInstruction);
                };
                body_start_new + position
            };
            let original = name(instruction).unwrap_or("");
            let backward = matches!(original, "JUMP_BACKWARD" | "JUMP_BACKWARD_NO_INTERRUPT");
            let (opcode_name, oparg) = if backward && target_new < new_offset {
                (original, ((new_offset + 1) - target_new) as u32)
            } else if backward {
                ("JUMP_FORWARD", (target_new - (new_offset + 1)) as u32)
            } else if target_new > new_offset {
                (original, (target_new - (new_offset + 1)) as u32)
            } else {
                return Err(BlockReason::UnsupportedInstruction);
            };
            rewritten.push(make(opcode_name, oparg, new_offset));
        } else {
            rewritten.push(Instruction {
                offset: new_offset,
                opcode: instruction.opcode,
                oparg: instruction.oparg,
                size: 1,
            });
        }
    }
    rewritten.push(make("LOAD_FAST", hidden_index as u32, increment_start));
    rewritten.push(make("LOAD_SMALL_INT", 1, increment_start + 1));
    rewritten.push(make("BINARY_OP", nb_index("NB_ADD"), increment_start + 2));
    rewritten.push(make("STORE_FAST", hidden_index as u32, increment_start + 3));
    let jump_oparg = ((jump_offset + 1) - head) as u32;
    rewritten.push(make("JUMP_BACKWARD", jump_oparg, jump_offset));
    for (offset, instruction) in after.iter().enumerate() {
        rewritten.push(Instruction {
            offset: after_start + offset,
            opcode: instruction.opcode,
            oparg: instruction.oparg,
            size: 1,
        });
    }
    Ok(Some((
        rewritten,
        2,
        vec![(container_slot, hidden_length)],
        vec![value_start + 2],
    )))
}
