// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`for i in range(n)` 的形状改写**：JIT 不认识 `FOR_ITER`，但可以把它改写成
//! 已支持的 `while` 形状（计数器就是循环变量本身）。
//!
//! 只接**最窄**的形态：`range(n)` 一个参数、直筒 body（无跳转/break/continue）、body 不写
//! 循环变量与界、循环后不读循环变量。改写失败 ⇒ 整帧回落，语义由解释器兜底。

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

/// body 里是否写 `slot`（含 packed 形态）。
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

/// 循环之后是否读 `slot`（含 packed 形态）。
fn loads_local(instruction: &Instruction, slot: usize) -> bool {
    match name(instruction) {
        Some("LOAD_FAST" | "LOAD_FAST_BORROW") => instruction.oparg as usize == slot,
        Some("LOAD_FAST_LOAD_FAST" | "LOAD_FAST_BORROW_LOAD_FAST_BORROW") => {
            (instruction.oparg >> 4) as usize == slot || (instruction.oparg & 0x0F) as usize == slot
        }
        Some("STORE_FAST_LOAD_FAST") => (instruction.oparg & 0x0F) as usize == slot,
        _ => false,
    }
}

/// 改写一个（且至多一个）range 循环。返回 `None` ⇒ 原样；`Some` ⇒ 新指令表 + range 名字守卫。
pub(crate) fn rewrite(
    code: &CodeObject,
    instructions: &[Instruction],
) -> Result<Option<(Vec<Instruction>, Vec<usize>)>, BlockReason> {
    let mut found: Option<(usize, usize, usize, usize, usize, usize, usize)> = None;
    for index in 0..instructions.len().saturating_sub(5) {
        let load = instructions[index];
        if name(&load) != Some("LOAD_GLOBAL") || load.oparg & 1 == 0 {
            continue;
        }
        let range_name = (load.oparg >> 1) as usize;
        if code.name_at(range_name) != Some("range") {
            continue;
        }
        // 1/2 参；3 参只接**常量正 step**（LOAD_SMALL_INT）。
        for nargs in 1..=3 {
            let call_index = index + 1 + nargs;
            if call_index + 3 >= instructions.len() {
                continue;
            }
            let arguments_ok = (index + 1..call_index).all(|argument| {
                matches!(
                    name(&instructions[argument]),
                    Some("LOAD_FAST" | "LOAD_FAST_BORROW" | "LOAD_SMALL_INT" | "LOAD_CONST")
                )
            });
            if !arguments_ok
                || name(&instructions[call_index]) != Some("CALL")
                || instructions[call_index].oparg as usize != nargs
                || name(&instructions[call_index + 1]) != Some("GET_ITER")
                || name(&instructions[call_index + 2]) != Some("FOR_ITER")
                || name(&instructions[call_index + 3]) != Some("STORE_FAST")
            {
                continue;
            }
            if found.is_some() {
                return Err(BlockReason::UnsupportedInstruction);
            }
            found = Some((
                index,
                nargs,
                call_index + 4,
                instructions[call_index + 2].offset,
                instructions[call_index + 2]
                    .jump_target()
                    .ok_or(BlockReason::Malformed)?,
                range_name,
                instructions[call_index + 3].oparg as usize,
            ));
            break;
        }
    }
    let Some((setup, nargs, body_start, for_offset, end_offset, range_name, loop_slot)) = found
    else {
        return Ok(None);
    };
    let end_index = instructions
        .iter()
        .position(|instruction| instruction.offset == end_offset)
        .ok_or(BlockReason::Malformed)?;
    if name(&instructions[end_index]) != Some("END_FOR")
        || instructions
            .get(end_index + 1)
            .map(name)
            .flatten()
            != Some("POP_ITER")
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
    if instructions[after_index..]
        .iter()
        .any(|instruction| loads_local(instruction, loop_slot))
    {
        return Err(BlockReason::UnsupportedInstruction);
    }
    if instructions[..setup]
        .iter()
        .chain(instructions[after_index..].iter())
        .any(|instruction| instruction.jump_target().is_some())
    {
        return Err(BlockReason::UnsupportedInstruction);
    }
    let step_instruction = if nargs == 3 {
        instructions[setup + 3]
    } else {
        make("LOAD_SMALL_INT", 1, 0)
    };
    let start_instruction = if nargs == 1 {
        make("LOAD_SMALL_INT", 0, 0)
    } else {
        instructions[setup + 1]
    };
    let stop_instruction = if nargs == 1 {
        instructions[setup + 1]
    } else {
        instructions[setup + 2]
    };
    let start_slot = match name(&start_instruction) {
        Some("LOAD_FAST" | "LOAD_FAST_BORROW") => Some(start_instruction.oparg as usize),
        _ => None,
    };
    let stop_slot = match name(&stop_instruction) {
        Some("LOAD_FAST" | "LOAD_FAST_BORROW") => Some(stop_instruction.oparg as usize),
        _ => None,
    };
    let step_slot = match name(&step_instruction) {
        Some("LOAD_FAST" | "LOAD_FAST_BORROW") => Some(step_instruction.oparg as usize),
        _ => None,
    };
    if start_slot == Some(loop_slot)
        || stop_slot == Some(loop_slot)
        || step_slot == Some(loop_slot)
    {
        return Err(BlockReason::UnsupportedInstruction);
    }
    for instruction in &instructions[body_start..jump_index] {
        if stores_local(instruction, loop_slot)
            || start_slot.is_some_and(|slot| stores_local(instruction, slot))
            || stop_slot.is_some_and(|slot| stores_local(instruction, slot))
            || step_slot.is_some_and(|slot| stores_local(instruction, slot))
            || matches!(name(instruction), Some("FOR_ITER" | "GET_ITER" | "END_FOR" | "POP_ITER"))
        {
            return Err(BlockReason::UnsupportedInstruction);
        }
    }

    let prefix = &instructions[..setup];
    let body = &instructions[body_start..jump_index];
    let after = &instructions[after_index..];
    let init = prefix.len();
    let head = init + 6;
    let negative = head + 9;
    let check_done = head + 13;
    let body_start_new = check_done;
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
    rewritten.push(Instruction {
        offset: init,
        opcode: start_instruction.opcode,
        oparg: start_instruction.oparg,
        size: 1,
    });
    rewritten.push(make("STORE_FAST", loop_slot as u32, init + 1));
    // step == 0（或非 int）在这里用整除守卫触发回落；step 在帧内不变（body 不写它）。
    rewritten.push(make("LOAD_SMALL_INT", 1, init + 2));
    rewritten.push(Instruction {
        offset: init + 3,
        opcode: step_instruction.opcode,
        oparg: step_instruction.oparg,
        size: 1,
    });
    rewritten.push(make(
        "BINARY_OP",
        nb_index("NB_FLOOR_DIVIDE"),
        init + 4,
    ));
    rewritten.push(make("POP_TOP", 0, init + 5));
    // head: step > 0 ? (i < stop) : (i > stop)
    rewritten.push(Instruction {
        offset: head,
        opcode: step_instruction.opcode,
        oparg: step_instruction.oparg,
        size: 1,
    });
    rewritten.push(make("LOAD_SMALL_INT", 0, head + 1));
    rewritten.push(make("COMPARE_OP", 148, head + 2));
    let negative_oparg = (negative - (head + 4)) as u32;
    rewritten.push(make("POP_JUMP_IF_FALSE", negative_oparg, head + 3));
    rewritten.push(make("LOAD_FAST", loop_slot as u32, head + 4));
    rewritten.push(Instruction {
        offset: head + 5,
        opcode: stop_instruction.opcode,
        oparg: stop_instruction.oparg,
        size: 1,
    });
    rewritten.push(make("COMPARE_OP", 18, head + 6));
    let exit_positive = (after_start - (head + 8)) as u32;
    rewritten.push(make("POP_JUMP_IF_FALSE", exit_positive, head + 7));
    let check_oparg = (check_done - (head + 9)) as u32;
    rewritten.push(make("JUMP_FORWARD", check_oparg, head + 8));
    rewritten.push(make("LOAD_FAST", loop_slot as u32, negative));
    rewritten.push(Instruction {
        offset: negative + 1,
        opcode: stop_instruction.opcode,
        oparg: stop_instruction.oparg,
        size: 1,
    });
    rewritten.push(make("COMPARE_OP", 148, negative + 2));
    let exit_negative = (after_start - (negative + 4)) as u32;
    rewritten.push(make("POP_JUMP_IF_FALSE", exit_negative, negative + 3));
    let body_old_offsets: Vec<usize> = body.iter().map(|instruction| instruction.offset).collect();
    for (offset, instruction) in body.iter().enumerate() {
        let new_offset = body_start_new + offset;
        if name(instruction) == Some("POP_TOP") {
            // `if cond: break` 的迭代器清理：把 POP_TOP 换成跳到循环出口；后面
            // 编译器复制的 after-loop 代码留在同一块里，codegen 在 JUMP_FORWARD 后不再发射。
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
            let target_new = if target == for_offset
                || target == instructions[jump_index].offset
            {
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
    rewritten.push(make("LOAD_FAST", loop_slot as u32, increment_start));
    rewritten.push(Instruction {
        offset: increment_start + 1,
        opcode: step_instruction.opcode,
        oparg: step_instruction.oparg,
        size: 1,
    });
    rewritten.push(make("BINARY_OP", nb_index("NB_ADD"), increment_start + 2));
    rewritten.push(make("STORE_FAST", loop_slot as u32, increment_start + 3));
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
    Ok(Some((rewritten, vec![range_name])))
}
