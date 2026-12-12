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
    let mut found: Option<(usize, usize, usize, usize, usize, usize)> = None;
    for index in 0..instructions.len().saturating_sub(5) {
        let load = instructions[index];
        if name(&load) != Some("LOAD_GLOBAL") || load.oparg & 1 == 0 {
            continue;
        }
        let range_name = (load.oparg >> 1) as usize;
        if code.name_at(range_name) != Some("range") {
            continue;
        }
        let bound = instructions[index + 1];
        let bound_ok = matches!(
            name(&bound),
            Some("LOAD_FAST" | "LOAD_FAST_BORROW" | "LOAD_SMALL_INT" | "LOAD_CONST")
        );
        if !bound_ok
            || name(&instructions[index + 2]) != Some("CALL")
            || instructions[index + 2].oparg != 1
            || name(&instructions[index + 3]) != Some("GET_ITER")
            || name(&instructions[index + 4]) != Some("FOR_ITER")
            || name(&instructions[index + 5]) != Some("STORE_FAST")
        {
            continue;
        }
        if found.is_some() {
            return Err(BlockReason::UnsupportedInstruction);
        }
        found = Some((
            index,
            index + 6,
            instructions[index + 4].offset,
            instructions[index + 4].jump_target().ok_or(BlockReason::Malformed)?,
            range_name,
            instructions[index + 5].oparg as usize,
        ));
    }
    let Some((setup, body_start, for_offset, end_offset, range_name, loop_slot)) = found else {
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
    // body 末尾的 JUMP_BACKWARD 必须回到 FOR_ITER；body 里不允许任何跳转（无 break/continue/if）。
    // 取**最后**一条回到 FOR_ITER 的 JUMP_BACKWARD：若 body 里有 if/continue，前面还有
    // 分支自己的 JUMP_BACKWARD，最后这条才是整个 for 的循环回边。
    let jump_index = (body_start..end_index)
        .rev()
        .find(|index| {
            name(&instructions[*index]) == Some("JUMP_BACKWARD")
                && instructions[*index].jump_target() == Some(for_offset)
        })
        .ok_or(BlockReason::UnsupportedInstruction)?;
    // 循环后不读循环变量（否则 for 结束后的 i 值语义不等价）。
    if instructions[after_index..]
        .iter()
        .any(|instruction| loads_local(instruction, loop_slot))
    {
        return Err(BlockReason::UnsupportedInstruction);
    }
    // 循环前/后不允许跳转（偏移会重排，不接）。
    if instructions[..setup]
        .iter()
        .chain(instructions[after_index..].iter())
        .any(|instruction| instruction.jump_target().is_some())
    {
        return Err(BlockReason::UnsupportedInstruction);
    }
    // body 不写循环变量/界，且不含 break 的 POP_TOP、嵌套迭代。
    let bound_local = match name(&instructions[setup + 1]) {
        Some("LOAD_FAST" | "LOAD_FAST_BORROW") => Some(instructions[setup + 1].oparg as usize),
        _ => None,
    };
    if bound_local == Some(loop_slot) {
        return Err(BlockReason::UnsupportedInstruction);
    }
    for instruction in &instructions[body_start..jump_index] {
        if stores_local(instruction, loop_slot)
            || bound_local.is_some_and(|slot| stores_local(instruction, slot))
            || name(instruction) == Some("POP_TOP")
            || matches!(name(instruction), Some("FOR_ITER" | "GET_ITER" | "END_FOR" | "POP_ITER"))
        {
            return Err(BlockReason::UnsupportedInstruction);
        }
    }

    let prefix = &instructions[..setup];
    let body = &instructions[body_start..jump_index];
    let after = &instructions[after_index..];
    let loop_head = prefix.len() + 2;
    let pop_jump = loop_head + 3;
    let body_start_new = loop_head + 4;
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
    rewritten.push(make("LOAD_SMALL_INT", 0, prefix.len()));
    rewritten.push(make("STORE_FAST", loop_slot as u32, prefix.len() + 1));
    rewritten.push(make("LOAD_FAST", loop_slot as u32, loop_head));
    rewritten.push(Instruction {
        offset: loop_head + 1,
        opcode: instructions[setup + 1].opcode,
        oparg: instructions[setup + 1].oparg,
        size: 1,
    });
    // `<` 的 COMPARE_OP 编码：index 0（低位的 bool 标记不影响 JIT 的 `oparg >> 5`）。
    rewritten.push(make("COMPARE_OP", 18, loop_head + 2));
    let pop_jump_oparg = (after_start - (pop_jump + 1)) as u32;
    rewritten.push(make("POP_JUMP_IF_FALSE", pop_jump_oparg, pop_jump));
    let body_old_offsets: Vec<usize> = body.iter().map(|instruction| instruction.offset).collect();
    for (offset, instruction) in body.iter().enumerate() {
        let new_offset = body_start_new + offset;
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
                    // break/跳出循环：带 POP_TOP，暂不接。
                    return Err(BlockReason::UnsupportedInstruction);
                };
                body_start_new + position
            };
            let original = name(instruction).unwrap_or("");
            let backward = matches!(original, "JUMP_BACKWARD" | "JUMP_BACKWARD_NO_INTERRUPT");
            let (opcode_name, oparg) = if backward && target_new < new_offset {
                (original, ((new_offset + 1) - target_new) as u32)
            } else if backward {
                // continue 在改写后落到 body 后面的 increment ⇒ 变成前向跳。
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
    rewritten.push(make("LOAD_SMALL_INT", 1, increment_start + 1));
    rewritten.push(make("BINARY_OP", nb_index("NB_ADD"), increment_start + 2));
    rewritten.push(make("STORE_FAST", loop_slot as u32, increment_start + 3));
    let jump_oparg = ((jump_offset + 1) - loop_head) as u32;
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
