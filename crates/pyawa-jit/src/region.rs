// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **第二层 JIT（loop-region）的编译期候选提取与合成 Plan。**
//!
//! 目前只接收**纯整数 `while` 循环**：循环内的指令必须是整帧白名单的纯 int 子集；
//! 循环外的指令完全忽略（整帧可因此拒绝）。区域用合成 Plan 描述：
//!
//! - 原循环头映射为 offset 0；
//! - 跳出区域的每条边接一个合成出口块：把**原 PC** 写隐藏局部 `nlocals`，再返回 0；
//! - 隐藏局部由 `execute::run_region` 取回，作为下一 PC。

use std::collections::HashMap;

use pyawa_core::decode::Instruction;
use pyawa_core::opcode::{get_nb_ops, opcode, opname};
use pyawa_core::{CodeObject, Instance};

use crate::predicate::{decode_all, BlockReason, Plan};

fn is_backward(name: &str) -> bool {
    matches!(name, "JUMP_BACKWARD" | "JUMP_BACKWARD_NO_INTERRUPT")
}

fn is_allowed(name: &str) -> bool {
    matches!(
        name,
        "RESUME"
            | "NOP"
            | "NOT_TAKEN"
            | "LOAD_SMALL_INT"
            | "LOAD_CONST"
            | "LOAD_FAST"
            | "LOAD_FAST_BORROW"
            | "LOAD_FAST_LOAD_FAST"
            | "LOAD_FAST_BORROW_LOAD_FAST_BORROW"
            | "STORE_FAST"
            | "STORE_FAST_LOAD_FAST"
            | "STORE_FAST_STORE_FAST"
            | "BINARY_OP"
            | "COMPARE_OP"
            | "POP_JUMP_IF_TRUE"
            | "POP_JUMP_IF_FALSE"
            | "POP_JUMP_IF_NONE"
            | "POP_JUMP_IF_NOT_NONE"
            | "JUMP_FORWARD"
            | "JUMP_BACKWARD"
            | "JUMP_BACKWARD_NO_INTERRUPT"
            | "TO_BOOL"
            | "COPY"
            | "SWAP"
            | "UNARY_NEGATIVE"
            | "UNARY_INVERT"
            | "UNARY_NOT"
            | "POP_TOP"
    )
}

fn is_int_binary(name: &str) -> bool {
    matches!(
        name,
        "NB_ADD"
            | "NB_INPLACE_ADD"
            | "NB_SUBTRACT"
            | "NB_INPLACE_SUBTRACT"
            | "NB_MULTIPLY"
            | "NB_INPLACE_MULTIPLY"
            | "NB_FLOOR_DIVIDE"
            | "NB_INPLACE_FLOOR_DIVIDE"
            | "NB_REMAINDER"
            | "NB_INPLACE_REMAINDER"
            | "NB_AND"
            | "NB_INPLACE_AND"
            | "NB_OR"
            | "NB_INPLACE_OR"
            | "NB_XOR"
            | "NB_INPLACE_XOR"
            | "NB_LSHIFT"
            | "NB_INPLACE_LSHIFT"
            | "NB_RSHIFT"
            | "NB_INPLACE_RSHIFT"
    )
}

fn nb_index(name: &str) -> Option<u32> {
    get_nb_ops()
        .iter()
        .position(|(candidate, _)| *candidate == name)
        .map(|index| index as u32)
}

fn make(opcode_name: &str, oparg: u32, offset: usize) -> Result<Instruction, BlockReason> {
    let Some(opcode) = opcode(opcode_name) else {
        return Err(BlockReason::UnsupportedInstruction);
    };
    Ok(Instruction { offset, opcode: opcode as u8, oparg, size: 1 })
}

/// 把 header 处的纯整数 while 循环提取成合成 Plan；其它形状一律拒绝。
pub fn compile_plan(
    instance: &Instance,
    code: &CodeObject,
    header: usize,
) -> Result<Plan, BlockReason> {
    let instructions = decode_all(code).ok_or(BlockReason::Malformed)?;
    if instructions
        .iter()
        .find(|instruction| instruction.offset == header)
        .and_then(|instruction| opname(u16::from(instruction.opcode)))
        == Some("FOR_ITER")
    {
        return compile_range_plan(instance, code, header, &instructions);
    }
    // 找 header 的最远回边。
    let backedge = instructions
        .iter()
        .filter(|instruction| {
            let Some(name) = opname(u16::from(instruction.opcode)) else {
                return false;
            };
            is_backward(name) && instruction.jump_target() == Some(header)
        })
        .max_by_key(|instruction| instruction.offset + instruction.size)
        .copied()
        .ok_or(BlockReason::UnsupportedInstruction)?;
    let region_end = backedge.offset + backedge.size;
    let region: Vec<Instruction> = instructions
        .iter()
        .filter(|instruction| {
            instruction.offset >= header && instruction.offset < region_end
        })
        .copied()
        .collect();
    if region.is_empty() || region[0].offset != header {
        return Err(BlockReason::Malformed);
    }

    // 先校验区域指令；区域外的任何东西都不看。
    let mut constants = HashMap::new();
    for instruction in &region {
        let Some(name) = opname(u16::from(instruction.opcode)) else {
            return Err(BlockReason::Malformed);
        };
        if name == "RETURN_VALUE" {
            return Err(BlockReason::UnsupportedInstruction);
        }
        if !is_allowed(name) {
            return Err(BlockReason::UnsupportedInstruction);
        }
        if name == "BINARY_OP" {
            let Some((binary, _)) = get_nb_ops().get(instruction.oparg as usize) else {
                return Err(BlockReason::Malformed);
            };
            if !is_int_binary(binary) {
                return Err(BlockReason::UnsupportedInstruction);
            }
        }
        if name == "LOAD_CONST" {
            let Some(constant) = code.constant(instruction.oparg as usize) else {
                return Err(BlockReason::NonIntegerConst);
            };
            let Some(value) = instance.int_value(constant) else {
                return Err(BlockReason::NonIntegerConst);
            };
            constants.insert(instruction.oparg as usize, value);
        }
    }

    // 收集跳出区域的边（循环正常退出 / break / 外层 continue）。
    let mut exits: Vec<usize> = Vec::new();
    for instruction in &region {
        if let Some(target) = instruction.jump_target() {
            if !(target >= header && target < region_end) && !exits.contains(&target) {
                exits.push(target);
            }
        }
    }
    // 纯 while 没有退出边（无限循环）时不接：无法确定返回 PC，也避免占住解释器。
    if exits.is_empty() {
        return Err(BlockReason::UnsupportedInstruction);
    }
    exits.sort_unstable();
    for &target in &exits {
        if target > u16::MAX as usize {
            return Err(BlockReason::UnsupportedInstruction);
        }
    }

    // 重映射原 offset → 合成 offset（连续 1 单元/条）。
    let mut mapping = HashMap::new();
    for (index, instruction) in region.iter().enumerate() {
        mapping.insert(instruction.offset, index);
    }
    let mut synthetic = Vec::new();
    let exit_base = region.len();
    let mut exit_mapping = HashMap::new();
    let mut exit_offsets = Vec::new();
    let mut exit_cursor = exit_base;
    for target in &exits {
        exit_mapping.insert(*target, exit_cursor);
        exit_offsets.push(exit_cursor);
        let length = if *target <= 255 { 2 } else { 6 };
        exit_cursor += length;
    }

    for (index, instruction) in region.iter().enumerate() {
        let name = opname(u16::from(instruction.opcode)).ok_or(BlockReason::Malformed)?;
        let new_offset = index;
        let mut oparg = instruction.oparg;
        if instruction.jump_target().is_some() {
            let target = instruction.jump_target().ok_or(BlockReason::Malformed)?;
            let Some(new_target) = mapping
                .get(&target)
                .copied()
                .or_else(|| exit_mapping.get(&target).copied())
            else {
                return Err(BlockReason::UnsupportedInstruction);
            };
            // 区域内的回边/前进边按相对偏移重算；跳到区域外的一律是前向出口块。
            if is_backward(name) {
                if new_target >= new_offset {
                    return Err(BlockReason::UnsupportedInstruction);
                }
                oparg = (new_offset + 1 - new_target) as u32;
            } else if new_target >= new_offset {
                oparg = (new_target - new_offset - 1) as u32;
            } else {
                return Err(BlockReason::UnsupportedInstruction);
            }
        }
        let mut rebuilt = make(&name, oparg, new_offset)?;
        rebuilt.size = 1;
        synthetic.push(rebuilt);
    }

    // 出口块：hidden = 原 PC; return 0（int）。
    let shift = nb_index("NB_LSHIFT").ok_or(BlockReason::UnsupportedInstruction)?;
    let or = nb_index("NB_OR").ok_or(BlockReason::UnsupportedInstruction)?;
    let mut cursor = exit_base;
    for (target, block_start) in exits.into_iter().zip(exit_offsets) {
        debug_assert_eq!(cursor, block_start);
        let target = target as u64;
        if target <= 255 {
            synthetic.push(make("LOAD_SMALL_INT", target as u32, cursor)?);
            cursor += 1;
        } else {
            synthetic.push(make("LOAD_SMALL_INT", (target >> 8) as u32, cursor)?);
            cursor += 1;
            synthetic.push(make("LOAD_SMALL_INT", 8, cursor)?);
            cursor += 1;
            synthetic.push(make("BINARY_OP", shift, cursor)?);
            cursor += 1;
            synthetic.push(make("LOAD_SMALL_INT", (target & 0xff) as u32, cursor)?);
            cursor += 1;
            synthetic.push(make("BINARY_OP", or, cursor)?);
            cursor += 1;
        }
        synthetic.push(make("RETURN_VALUE", 0, cursor)?);
        cursor += 1;
    }

    Ok(Plan {
        instructions: synthetic,
        constants,
        nlocals: code.nlocals(),
        stacksize: code.stacksize() + 8,
        range_guards: Vec::new(),
        extra_locals: 0,
        initialized_locals: Vec::new(),
        builtin_callables: Vec::new(),
        object_globals: Vec::new(),
        iter_subscripts: Vec::new(),
        method_calls: Vec::new(),
        general_method_calls: Vec::new(),
        object_add_tails: Vec::new(),
        object_mul_tails: Vec::new(),
        add_len_tails: Vec::new(),
        mul_len_tails: Vec::new(),
        method_len_tails: Vec::new(),
        writeback_locals: true,
        value_calls: Vec::new(),
        tail_only: false,
    })
}


fn loads_local(instruction: &Instruction, slot: usize) -> bool {
    match opname(u16::from(instruction.opcode)) {
        Some("LOAD_FAST" | "LOAD_FAST_BORROW") => instruction.oparg as usize == slot,
        Some("LOAD_FAST_LOAD_FAST" | "LOAD_FAST_BORROW_LOAD_FAST_BORROW") => {
            (instruction.oparg >> 4) as usize == slot || (instruction.oparg & 0x0F) as usize == slot
        }
        Some("STORE_FAST_LOAD_FAST") => (instruction.oparg & 0x0F) as usize == slot,
        _ => false,
    }
}

fn stores_local(instruction: &Instruction, slot: usize) -> bool {
    match opname(u16::from(instruction.opcode)) {
        Some("STORE_FAST") => instruction.oparg as usize == slot,
        Some("STORE_FAST_LOAD_FAST") => (instruction.oparg >> 4) as usize == slot,
        Some("STORE_FAST_STORE_FAST") => {
            (instruction.oparg >> 4) as usize == slot
                || (instruction.oparg & 0x0F) as usize == slot
        }
        _ => false,
    }
}

fn push_exit_return(
    synthetic: &mut Vec<Instruction>,
    cursor: &mut usize,
    target: usize,
) -> Result<(), BlockReason> {
    if target > 255 {
        let shift = nb_index("NB_LSHIFT").ok_or(BlockReason::UnsupportedInstruction)?;
        let or = nb_index("NB_OR").ok_or(BlockReason::UnsupportedInstruction)?;
        synthetic.push(make("LOAD_SMALL_INT", (target >> 8) as u32, *cursor)?);
        *cursor += 1;
        synthetic.push(make("LOAD_SMALL_INT", 8, *cursor)?);
        *cursor += 1;
        synthetic.push(make("BINARY_OP", shift, *cursor)?);
        *cursor += 1;
        synthetic.push(make("LOAD_SMALL_INT", (target & 0xff) as u32, *cursor)?);
        *cursor += 1;
        synthetic.push(make("BINARY_OP", or, *cursor)?);
        *cursor += 1;
    } else {
        synthetic.push(make("LOAD_SMALL_INT", target as u32, *cursor)?);
        *cursor += 1;
    }
    synthetic.push(make("RETURN_VALUE", 0, *cursor)?);
    *cursor += 1;
    Ok(())
}

fn compile_range_plan(
    instance: &Instance,
    code: &CodeObject,
    header: usize,
    instructions: &[Instruction],
) -> Result<Plan, BlockReason> {
    let h = instructions
        .iter()
        .position(|instruction| instruction.offset == header)
        .ok_or(BlockReason::Malformed)?;
    // 识别 `range(...)`（1/2/3 参）；起始值在回边之后不再需要，stop 保留，
    // 3 参 step 只接正的小整数常量（负 step 暂不接）。
    let mut setup = None;
    for nargs in 1..=3usize {
        if h < 3 + nargs {
            continue;
        }
        let load_index = h - 3 - nargs;
        let load_range = instructions[load_index];
        if opname(u16::from(load_range.opcode)) != Some("LOAD_GLOBAL")
            || load_range.oparg & 1 == 0
        {
            continue;
        }
        let call = instructions[h - 2];
        let get_iter = instructions[h - 1];
        if opname(u16::from(call.opcode)) != Some("CALL")
            || call.oparg as usize != nargs
            || opname(u16::from(get_iter.opcode)) != Some("GET_ITER")
            || opname(u16::from(instructions[h].opcode)) != Some("FOR_ITER")
        {
            continue;
        }
        let args = &instructions[load_index + 1..load_index + 1 + nargs];
        if args.iter().any(|instruction| {
            !matches!(
                opname(u16::from(instruction.opcode)),
                Some("LOAD_FAST" | "LOAD_FAST_BORROW" | "LOAD_SMALL_INT" | "LOAD_CONST")
            )
        }) {
            continue;
        }
        setup = Some((nargs, load_index, load_range, args));
        break;
    }
    let Some((nargs, _load_index, load_range, args)) = setup else {
        return Err(BlockReason::UnsupportedInstruction);
    };
    let range_name = (load_range.oparg >> 1) as usize;
    if code.name_at(range_name) != Some("range") {
        return Err(BlockReason::UnsupportedInstruction);
    }
    let stop_arg = if nargs >= 2 { args[1] } else { args[0] };
    // 3 参 step 只接正的小整数常量。
    let step = if nargs == 3 {
        let step_arg = args[2];
        if opname(u16::from(step_arg.opcode)) != Some("LOAD_SMALL_INT")
            || step_arg.oparg == 0
        {
            return Err(BlockReason::UnsupportedInstruction);
        }
        step_arg.oparg as i64
    } else {
        1
    };
    let Some(next) = instructions.get(h + 1) else {
        return Err(BlockReason::Malformed);
    };
    if opname(u16::from(next.opcode)) != Some("STORE_FAST") {
        return Err(BlockReason::UnsupportedInstruction);
    }
    let loop_slot = next.oparg as usize;
    let mut exit_target = instructions[h]
        .jump_target()
        .ok_or(BlockReason::Malformed)?;
    // `FOR_ITER` 耗尽时会为 `END_FOR` 压占位；region 从回边继续、没有 FOR_ITER，
    // 所以跳过 END_FOR，直接从 POP_ITER 返回（栈上保留迭代器）。
    if let Some(end_for) = instructions
        .iter()
        .find(|instruction| instruction.offset == exit_target)
    {
        if opname(u16::from(end_for.opcode)) == Some("END_FOR") {
            exit_target += end_for.size;
        } else {
            return Err(BlockReason::UnsupportedInstruction);
        }
    } else {
        return Err(BlockReason::UnsupportedInstruction);
    }
    let Some(backedge_index) = instructions[h + 2..].iter().position(|instruction| {
        is_backward(opname(u16::from(instruction.opcode)).unwrap_or(""))
            && instruction.jump_target() == Some(header)
    }) else {
        return Err(BlockReason::UnsupportedInstruction);
    };
    let backedge_index = h + 2 + backedge_index;
    let backedge = instructions[backedge_index];
    if opname(u16::from(backedge.opcode)) != Some("JUMP_BACKWARD") {
        return Err(BlockReason::UnsupportedInstruction);
    }
    let body = &instructions[h + 2..backedge_index];
    if body.is_empty() {
        return Err(BlockReason::UnsupportedInstruction);
    }

    // range(stop) 的 stop：局部或精确 int 常量；不允许循环体写 loop/stop。
    enum Stop {
        Local(usize),
        Value(i64),
        Const(usize, i64),
    }
    let stop = match opname(u16::from(stop_arg.opcode)) {
        Some("LOAD_FAST" | "LOAD_FAST_BORROW") => Stop::Local(stop_arg.oparg as usize),
        Some("LOAD_SMALL_INT") => Stop::Value(stop_arg.oparg as i64),
        Some("LOAD_CONST") => {
            let Some(constant) = code.constant(stop_arg.oparg as usize) else {
                return Err(BlockReason::NonIntegerConst);
            };
            let Some(value) = instance.int_value(constant) else {
                return Err(BlockReason::NonIntegerConst);
            };
            Stop::Const(stop_arg.oparg as usize, value)
        }
        _ => return Err(BlockReason::UnsupportedInstruction),
    };
    if let Stop::Local(slot) = stop {
        if slot == loop_slot {
            return Err(BlockReason::UnsupportedInstruction);
        }
    }
    // 循环之后不读循环变量（for 循环语义的最后值不能由本 region 的递增形态表示）。
    if instructions[backedge_index + 1..]
        .iter()
        .any(|instruction| loads_local(instruction, loop_slot))
    {
        return Err(BlockReason::UnsupportedInstruction);
    }

    let mut constants = HashMap::new();
    if let Stop::Const(index, value) = stop {
        constants.insert(index, value);
    }
    for instruction in body {
        let name = opname(u16::from(instruction.opcode)).ok_or(BlockReason::Malformed)?;
        if instruction.jump_target().is_some()
            || !is_allowed(name)
            || name == "RETURN_VALUE"
            || matches!(name, "FOR_ITER" | "GET_ITER" | "END_FOR" | "POP_ITER")
        {
            return Err(BlockReason::UnsupportedInstruction);
        }
        if name == "BINARY_OP" {
            let Some((binary, _)) = get_nb_ops().get(instruction.oparg as usize) else {
                return Err(BlockReason::Malformed);
            };
            if !is_int_binary(binary) {
                return Err(BlockReason::UnsupportedInstruction);
            }
        }
        if name == "LOAD_CONST" {
            let Some(constant) = code.constant(instruction.oparg as usize) else {
                return Err(BlockReason::NonIntegerConst);
            };
            let Some(value) = instance.int_value(constant) else {
                return Err(BlockReason::NonIntegerConst);
            };
            constants.insert(instruction.oparg as usize, value);
        }
        if stores_local(instruction, loop_slot) {
            return Err(BlockReason::UnsupportedInstruction);
        }
        if let Stop::Local(slot) = stop {
            if stores_local(instruction, slot) {
                return Err(BlockReason::UnsupportedInstruction);
            }
        }
    }

    let add = nb_index("NB_ADD").ok_or(BlockReason::UnsupportedInstruction)?;
    let mut synthetic = Vec::new();
    let mut cursor = 0usize;
    synthetic.push(make("LOAD_FAST", loop_slot as u32, cursor)?);
    cursor += 1;
    if !(0..=255).contains(&step) {
        return Err(BlockReason::UnsupportedInstruction);
    }
    synthetic.push(make("LOAD_SMALL_INT", step as u32, cursor)?);
    cursor += 1;
    synthetic.push(make("BINARY_OP", add, cursor)?);
    cursor += 1;
    synthetic.push(make("STORE_FAST", loop_slot as u32, cursor)?);
    cursor += 1;
    synthetic.push(make("LOAD_FAST", loop_slot as u32, cursor)?);
    cursor += 1;
    match stop {
        Stop::Local(slot) => {
            synthetic.push(make("LOAD_FAST", slot as u32, cursor)?);
        }
        Stop::Value(value) | Stop::Const(_, value) => {
            if !(0..=255).contains(&value) {
                return Err(BlockReason::UnsupportedInstruction);
            }
            synthetic.push(make("LOAD_SMALL_INT", value as u32, cursor)?);
        }
    }
    cursor += 1;
    // `<`（与 range 改写同口径：cmp 下标 0）。
    synthetic.push(make("COMPARE_OP", 18, cursor)?);
    cursor += 1;
    let jump_index = cursor;
    synthetic.push(make("POP_JUMP_IF_FALSE", 0, cursor)?);
    cursor += 1;

    // 循环体（无跳转），接回边。
    for instruction in body {
        let name = opname(u16::from(instruction.opcode)).ok_or(BlockReason::Malformed)?;
        synthetic.push(make(&name, instruction.oparg, cursor)?);
        cursor += 1;
    }
    let backedge_offset = cursor;
    synthetic.push(make(
        "JUMP_BACKWARD",
        (backedge_offset + 1) as u32,
        backedge_offset,
    )?);
    cursor += 1;
    let exit_offset = cursor;
    // 修正 prelude 的条件跳转到出口块。
    synthetic[jump_index].oparg = (exit_offset - (jump_index + 1)) as u32;
    push_exit_return(&mut synthetic, &mut cursor, exit_target)?;

    Ok(Plan {
        instructions: synthetic,
        constants,
        nlocals: code.nlocals(),
        stacksize: code.stacksize() + 8,
        range_guards: vec![range_name],
        extra_locals: 0,
        initialized_locals: Vec::new(),
        builtin_callables: Vec::new(),
        object_globals: Vec::new(),
        iter_subscripts: Vec::new(),
        method_calls: Vec::new(),
        general_method_calls: Vec::new(),
        object_add_tails: Vec::new(),
        object_mul_tails: Vec::new(),
        add_len_tails: Vec::new(),
        mul_len_tails: Vec::new(),
        method_len_tails: Vec::new(),
        writeback_locals: true,
        value_calls: Vec::new(),
        tail_only: false,
    })
}
