//! **W4a-1（round 323）**：`CodeObject` 私有执行计划与单条超指令 `ADD_CONST_LOCAL`。
//!
//! `co_code`/`dis` 不变；计划只在**执行器**内使用，守卫失败从首条原指令回落。

use crate::code::CodeObject;
use crate::instance::Instance;
use crate::{ExecError, Frame};

fn const_amount(
    instance: &Instance,
    code: &CodeObject,
    instruction: &crate::decode::Instruction,
    load_small: Option<u8>,
    load_const: Option<u8>,
) -> Option<i64> {
    if Some(instruction.opcode) == load_small {
        return Some(instruction.oparg as i64);
    }
    if Some(instruction.opcode) == load_const {
        return is_exact_int(instance, code.constant(instruction.oparg as usize)?);
    }
    None
}

#[derive(Clone, Copy)]
pub enum QuickFused {
    AddConstLocal { local: u32, amount: i64, next_offset: usize },
    AddConstLocalFromStoreLoad { store_slot: u32, local: u32, amount: i64, next_offset: usize },
}

pub struct QuickPlan {
    pub(crate) entries: Vec<Option<QuickFused>>,
    pub(crate) hits: core::cell::Cell<u64>,
}

fn is_exact_int(instance: &Instance, value: core::ptr::NonNull<crate::Header>) -> Option<i64> {
    if instance.type_of(value) != instance.singletons().int_type() {
        return None;
    }
    instance.int_value(value)
}

/// 懒建计划：只找 `LOAD_FAST x; LOAD_SMALL_INT/LOAD_CONST c; BINARY_OP add/sub; STORE_FAST x`。
pub(crate) fn ensure(
    instance: &Instance,
    frame: &Frame,
    code: &CodeObject,
) {
    if frame.quick_plan_ready() {
        return;
    }
    let words = code.code().len() / 2;
    let mut entries = vec![None; words];
    let mut decoder = crate::decode::Decoder::new(code.code());
    let mut instructions = Vec::new();
    while let Ok(Some(instruction)) = decoder.next_instruction() {
        instructions.push(instruction);
        if instructions.len() > 1_000_000 {
            return;
        }
    }
    let load_fast = crate::opcode::opcode("LOAD_FAST").map(|op| op as u8);
    let load_const = crate::opcode::opcode("LOAD_CONST").map(|op| op as u8);
    let load_small = crate::opcode::opcode("LOAD_SMALL_INT").map(|op| op as u8);
    let binary = crate::opcode::opcode("BINARY_OP").map(|op| op as u8);
    let store_fast = crate::opcode::opcode("STORE_FAST").map(|op| op as u8);
    let store_load = crate::opcode::opcode("STORE_FAST_LOAD_FAST").map(|op| op as u8);
    let load_fast_borrow = crate::opcode::opcode("LOAD_FAST_BORROW").map(|op| op as u8);
    let for_iter = crate::opcode::opcode("FOR_ITER").map(|op| op as u8);
    // 形态 B：STORE_FAST; LOAD_FAST_BORROW; const; BINARY_OP add; STORE_FAST
    for index in 0..instructions.len().saturating_sub(4) {
        let (a, l, b, c, d) = (
            &instructions[index],
            &instructions[index + 1],
            &instructions[index + 2],
            &instructions[index + 3],
            &instructions[index + 4],
        );
        if index == 0 || instructions[index - 1].opcode != for_iter.unwrap_or(255) {
            continue;
        }
        if Some(a.opcode) != store_fast
            || (Some(l.opcode) != load_fast && Some(l.opcode) != load_fast_borrow)
            || Some(c.opcode) != binary
            || Some(d.opcode) != store_fast
        {
            continue;
        }
        let Some(amount) = const_amount(instance, code, b, load_small, load_const) else { continue; };
        let Some(name) = crate::opcode::get_nb_ops().get(c.oparg as usize).map(|(n, _)| *n) else { continue; };
        if name != "NB_ADD" && name != "NB_INPLACE_ADD" {
            continue;
        }
        if a.oparg == l.oparg || d.oparg != l.oparg {
            continue;
        }
        entries[a.offset / 2] = Some(QuickFused::AddConstLocalFromStoreLoad {
            store_slot: a.oparg,
            local: l.oparg,
            amount,
            next_offset: d.offset + d.size,
        });
    }
    for index in 0..instructions.len().saturating_sub(3) {
        // 形态 A：STORE_FAST_LOAD_FAST; LOAD_SMALL_INT; BINARY_OP add; STORE_FAST
        {
            let (a, b, c, d) = (
                &instructions[index],
                &instructions[index + 1],
                &instructions[index + 2],
                &instructions[index + 3],
            );
            if index > 0 && instructions[index - 1].opcode == for_iter.unwrap_or(255)
                && Some(a.opcode) == store_load
                && Some(c.opcode) == binary
                && Some(d.opcode) == store_fast
            {
                if let (Some(amount), true) = (const_amount(instance, code, b, load_small, load_const), true) {
                    if let Some(name) = crate::opcode::get_nb_ops().get(c.oparg as usize).map(|(n, _)| *n) {
                        if name == "NB_ADD" || name == "NB_INPLACE_ADD" {
                            let store_slot = a.oparg >> 4;
                            let local = a.oparg & 0x0F;
                            if store_slot != local && d.oparg == local {
                                entries[a.offset / 2] = Some(QuickFused::AddConstLocalFromStoreLoad {
                                    store_slot,
                                    local,
                                    amount,
                                    next_offset: d.offset + d.size,
                                });
                            }
                        }
                    }
                }
            }
        }
        let (a, b, c, d) = (
            &instructions[index],
            &instructions[index + 1],
            &instructions[index + 2],
            &instructions[index + 3],
        );
        if Some(a.opcode) != load_fast || Some(c.opcode) != binary || Some(d.opcode) != store_fast {
            continue;
        }
        if Some(b.opcode) != load_small && Some(b.opcode) != load_const {
            continue;
        }
        if c.oparg as usize >= crate::opcode::get_nb_ops().len() {
            continue;
        }
        let name = crate::opcode::get_nb_ops()[c.oparg as usize].0;
        if name != "NB_ADD" && name != "NB_INPLACE_ADD" {
            continue;
        }
        let amount = if Some(b.opcode) == load_small {
            b.oparg as i64
        } else {
            let Some(value) = code.constant(b.oparg as usize) else { continue; };
            let Some(amount) = is_exact_int(instance, value) else { continue; };
            amount
        };
        if a.oparg != d.oparg {
            continue;
        }
        entries[a.offset / 2] = Some(QuickFused::AddConstLocal {
            local: a.oparg,
            amount,
            next_offset: d.offset + d.size,
        });
    }
    frame.install_quick_plan(QuickPlan { entries, hits: core::cell::Cell::new(0) });
}

/// 尝试执行当前偏移的融合项；返回 `true` 表示已消费本组并推进 decoder。
pub(crate) fn try_execute(
    instance: &Instance,
    frame: &Frame,
    _code: &CodeObject,
    offset: usize,
    decoder: &mut crate::decode::Decoder,
) -> Result<bool, ExecError> {
    if frame.trace_active() || frame.has_suspension() {
        return Ok(false);
    }
    let (store_slot, local, amount, next_offset) = match frame.quick_fused_at(offset) {
        Some(QuickFused::AddConstLocal { local, amount, next_offset }) => (None, local, amount, next_offset),
        Some(QuickFused::AddConstLocalFromStoreLoad { store_slot, local, amount, next_offset }) => {
            (Some(store_slot), local, amount, next_offset)
        }
        None => return Ok(false),
    };
    let Some(current) = frame.local_plain(local as usize) else { return Ok(false); };
    let Some(current_value) = is_exact_int(instance, current) else { return Ok(false); };
    let Some(value) = current_value.checked_add(amount) else { return Ok(false); };
    if let Some(store_slot) = store_slot {
        let item = frame.pop_fast();
        match frame.set_local(store_slot as usize, Some(item)) {
            Ok(previous) => {
                if let Some(previous) = previous {
                    // SAFETY: 旧值由本帧交出。
                    unsafe { instance.release_object(previous.as_ptr()) };
                }
            }
            Err(error) => {
                // SAFETY: item 未入槽，归还。
                unsafe { instance.release_object(item.as_ptr()) };
                return Err(ExecError::Frame(error));
            }
        }
    }
    let result = instance.new_int(value);
    match frame.set_local(local as usize, Some(result)) {
        Ok(previous) => {
            if let Some(previous) = previous {
                // SAFETY: 旧值由本帧交出。
                unsafe { instance.release_object(previous.as_ptr()) };
            }
            frame.quickening_hit();
            decoder.set_position(next_offset);
            Ok(true)
        }
        Err(error) => {
            // SAFETY: result 尚未交给帧。
            unsafe { instance.release_object(result.as_ptr()) };
            Err(ExecError::Frame(error))
        }
    }
}
