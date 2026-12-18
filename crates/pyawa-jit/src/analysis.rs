// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 整帧 JIT **共用的控制流分析**：算出每个可达指令的行前栈深、块起点与偏移索引。
//!
//! 两个后端（native 的 Cranelift 与 wasm 的 JS 源码）都从同一份 [`Analysis`] 出发，
//! 保证「块边界／栈深」只有一处口径（`DESIGN-JIT` §7）。本模块**不生成任何代码**，
//! 只读 [`Plan`] 的形状。

use std::collections::{HashMap, HashSet};

use pyawa_core::decode::Instruction;
use pyawa_core::opcode;

use crate::predicate::{BlockReason, Plan};

/// 控制流分析的结果：每个可达指令的**进入栈深**、块起点、偏移 → 下标。
pub(crate) struct Analysis {
    /// 指令偏移 → 执行它**之前**的操作数栈深度。
    pub(crate) sp_before: HashMap<usize, usize>,
    /// 块起点偏移（升序）：帧入口、跳转目标、终结指令之后。
    pub(crate) starts: Vec<usize>,
    /// 指令偏移 → 指令表下标。
    pub(crate) index_of: HashMap<usize, usize>,
}

/// 用 `pyawa_core::opcode::stack_effect`（`BC` 的唯一口径）做一次栈深数据流。
///
/// 任一处栈深不自洽、为负、超过 `co_stacksize` ⇒ [`BlockReason::Malformed`]（不猜）。
pub(crate) fn analyze(plan: &Plan) -> Result<Analysis, BlockReason> {
    let instructions = &plan.instructions;
    let mut index_of = HashMap::with_capacity(instructions.len());
    for (index, instruction) in instructions.iter().enumerate() {
        index_of.insert(instruction.offset, index);
    }
    let first = instructions.first().ok_or(BlockReason::Malformed)?.offset;
    let mut sp_before: HashMap<usize, usize> = HashMap::new();
    sp_before.insert(first, 0);
    let mut pending = vec![first];
    while let Some(offset) = pending.pop() {
        let sp = sp_before[&offset];
        let index = index_of[&offset];
        let instruction = instructions[index];
        let name = opcode::opname(u16::from(instruction.opcode)).ok_or(BlockReason::Malformed)?;
        let jump = instruction.jump_target();
        // 条件跳转要分别看「跳过去」与「落下来」两个栈深；普通指令只有一个增量。
        let taken = match jump {
            Some(_) => Some(delta(&instruction, Some(true))?),
            None => None,
        };
        let fall = match jump {
            Some(_) => Some(delta(&instruction, Some(false))?),
            None => Some(delta(&instruction, None)?),
        };
        if let (Some(target), Some(taken)) = (jump, taken) {
            record(&mut sp_before, &mut pending, plan, target, sp, taken)?;
        }
        if let Some(fall) = fall {
            // 无条件跳转与返回没有落穿边。漏掉 `JUMP_FORWARD` 会把 `else` 体算进 `if` 体。
            let continues = !matches!(
                name,
                "JUMP_BACKWARD"
                    | "JUMP_BACKWARD_NO_INTERRUPT"
                    | "JUMP_FORWARD"
                    | "RETURN_VALUE"
            );
            if continues {
                if let Some(next) = instructions.get(index + 1) {
                    record(&mut sp_before, &mut pending, plan, next.offset, sp, fall)?;
                }
            }
        }
    }

    // 块起点 = 帧入口 ∪ 跳转目标 ∪ 终结指令之后（都只取**可达**的那些）。
    let mut starts: Vec<usize> = Vec::new();
    let mut seen: HashSet<usize> = HashSet::new();
    let add_start = |offset: usize, starts: &mut Vec<usize>, seen: &mut HashSet<usize>| {
        if sp_before.contains_key(&offset) && seen.insert(offset) {
            starts.push(offset);
        }
    };
    add_start(first, &mut starts, &mut seen);
    for (index, instruction) in instructions.iter().enumerate() {
        if !sp_before.contains_key(&instruction.offset) {
            continue;
        }
        if let Some(target) = instruction.jump_target() {
            add_start(target, &mut starts, &mut seen);
        }
        let name = opcode::opname(u16::from(instruction.opcode)).ok_or(BlockReason::Malformed)?;
        if is_terminator(name) {
            if let Some(next) = instructions.get(index + 1) {
                add_start(next.offset, &mut starts, &mut seen);
            }
        }
    }
    starts.sort_unstable();
    Ok(Analysis { sp_before, starts, index_of })
}

/// 一条指令的栈深增量（`BC` 的 `stack_effect`；失败即形状不合法）。
fn delta(instruction: &Instruction, jump: Option<bool>) -> Result<i32, BlockReason> {
    opcode::stack_effect(u16::from(instruction.opcode), Some(i64::from(instruction.oparg)), jump)
        .map_err(|_| BlockReason::Malformed)
}

/// 记一条 `sp_before`；同一偏移被两条路径以不同栈深到达 ⇒ 形状不合法。
fn record(
    sp_before: &mut HashMap<usize, usize>,
    pending: &mut Vec<usize>,
    plan: &Plan,
    offset: usize,
    sp: usize,
    delta: i32,
) -> Result<(), BlockReason> {
    let depth = usize::try_from(sp as i64 + i64::from(delta)).map_err(|_| BlockReason::Malformed)?;
    if depth > plan.stacksize {
        return Err(BlockReason::Malformed);
    }
    match sp_before.get(&offset) {
        Some(existing) if *existing != depth => Err(BlockReason::Malformed),
        Some(_) => Ok(()),
        None => {
            sp_before.insert(offset, depth);
            pending.push(offset);
            Ok(())
        }
    }
}

/// 会终结当前块的指令（块翻译到此为止）。
fn is_terminator(name: &str) -> bool {
    matches!(
        name,
        "POP_JUMP_IF_TRUE"
            | "POP_JUMP_IF_FALSE"
            | "JUMP_FORWARD"
            | "JUMP_BACKWARD"
            | "JUMP_BACKWARD_NO_INTERRUPT"
            | "RETURN_VALUE"
    )
}

#[allow(dead_code)] // A 案的 wasm 构建不使用全局槽；native / B 用。
/// `LOAD_GLOBAL` 的 `co_names` 下标（按首次出现顺序去重）。
///
/// 入口用它在**进帧前**把全局值预解析成 `i64` 数组；生成代码只读这份数组，
/// 因此帧内没有全局查找/调用，也不受帧执行期间全局被改写的影响（帧内没有 CALL）。
pub(crate) fn global_slots(plan: &Plan) -> Vec<usize> {
    let mut slots = Vec::new();
    for instruction in &plan.instructions {
        if opcode::opname(u16::from(instruction.opcode)) == Some("LOAD_GLOBAL")
            && (instruction.oparg & 1 == 0
                || plan.object_globals.contains(&((instruction.oparg >> 1) as usize)))
        {
            let index = (instruction.oparg >> 1) as usize;
            if !slots.contains(&index) {
                slots.push(index);
            }
        }
    }
    slots
}

#[allow(dead_code)]
/// `LOAD_GLOBAL` 的名字下标 → 它在 [`global_slots`] 里的槽号。
pub(crate) fn global_slot(plan: &Plan, name_index: usize) -> Option<usize> {
    global_slots(plan).iter().position(|index| *index == name_index)
}
