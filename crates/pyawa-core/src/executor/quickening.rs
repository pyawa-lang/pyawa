//! **W4a-1（round 323）**：`CodeObject` 私有执行计划与单条超指令 `ADD_CONST_LOCAL`。
//!
//! `co_code`/`dis` 不变；计划只在**执行器**内使用，守卫失败从首条原指令回落。

use crate::code::{CodeObject, QuickFused, QuickPlan};
use crate::instance::Instance;
use crate::{ExecError, Frame, Header, HotId};
use core::ptr::NonNull;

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

fn is_exact_int(instance: &Instance, value: core::ptr::NonNull<crate::Header>) -> Option<i64> {
    if instance.type_of(value) != instance.singletons().int_type() {
        return None;
    }
    instance.int_value(value)
}

/// 懒建计划：只找 `LOAD_FAST x; LOAD_SMALL_INT/LOAD_CONST c; BINARY_OP add/sub; STORE_FAST x`。
fn add_len_list_window_fits(len: usize, index: usize) -> bool {
    index.checked_add(8).is_some_and(|end| end <= len)
}

pub(crate) fn ensure(instance: &Instance, code: &CodeObject) {
    if code.quick_plan_ready() {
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
    let load_global = crate::opcode::opcode("LOAD_GLOBAL").map(|op| op as u8);
    let load_borrow = crate::opcode::opcode("LOAD_FAST_BORROW").map(|op| op as u8);
    let build_list = crate::opcode::opcode("BUILD_LIST").map(|op| op as u8);
    let call = crate::opcode::opcode("CALL").map(|op| op as u8);
    let is_add = |oparg: u32| {
        crate::opcode::get_nb_ops()
            .get(oparg as usize)
            .map(|(name, _)| name.ends_with("ADD"))
            .unwrap_or(false)
    };
    let after_for = |index: usize| index > 0 && instructions[index - 1].opcode == for_iter.unwrap_or(255);
    for index in 0..instructions.len().saturating_sub(7) {
        if !add_len_list_window_fits(instructions.len(), index) {
            continue;
        }
        let body = &instructions[index..];
        // ADD_LEN_LIST：STORE_FAST; LOAD_FAST[_BORROW]; LOAD_GLOBAL len; LOAD_SMALL_INT 1;
        // BUILD_LIST 1; CALL 1; BINARY add; STORE_FAST
        if after_for(index)
            && Some(body[0].opcode) == store_fast
            && (Some(body[1].opcode) == load_fast || Some(body[1].opcode) == load_borrow)
            && Some(body[2].opcode) == load_global
            && Some(body[3].opcode) == load_small
            && Some(body[4].opcode) == build_list
            && Some(body[5].opcode) == call
            && Some(body[6].opcode) == binary
            && is_add(body[6].oparg)
            && Some(body[7].opcode) == store_fast
            && body[0].oparg != body[1].oparg
            && body[1].oparg == body[7].oparg
            && body[3].oparg == 1
            && body[4].oparg == 1
            && body[5].oparg == 1
        {
            entries[body[0].offset / 2] = Some(QuickFused::AddLenList {
                store_slot: body[0].oparg,
                local: body[1].oparg,
                global_index: body[2].oparg >> 1,
                next_offset: body[7].offset + body[7].size,
            });
        }
    }
    let has_any = entries.iter().any(Option::is_some);
    code.install_quick_plan(QuickPlan { entries, has_any, hits: core::cell::Cell::new(0) });
}

/// 尝试执行当前偏移的融合项；返回 `true` 表示已消费本组并推进 decoder。
pub(crate) fn try_execute(
    instance: &Instance,
    frame: &Frame,
    code: &CodeObject,
    plan: &crate::code::QuickPlan,
    offset: usize,
    decoder: &mut crate::decode::Decoder,
) -> Result<bool, ExecError> {
    if frame.trace_active() || frame.has_suspension() {
        return Ok(false);
    }
    let apply_add = |local: u32, amount: i64| -> Option<NonNull<Header>> {
        let current = frame.local_plain(local as usize)?;
        let current = is_exact_int(instance, current)?;
        let value = current.checked_add(amount)?;
        Some(instance.new_int(value))
    };
    let fused = plan.entries.get(offset / 2).copied().flatten();
    match fused {
        Some(QuickFused::AddConstLocal { local, amount, next_offset }) => {
            let Some(result) = apply_add(local, amount) else { return Ok(false); };
            finish_quick(instance, frame, plan, local, result, next_offset, decoder)
        }
        Some(QuickFused::AddConstLocalFromStoreLoad { store_slot, local, amount, next_offset }) => {
            let Some(result) = apply_add(local, amount) else { return Ok(false); };
            store_loop_item(instance, frame, store_slot, result)?;
            finish_quick(instance, frame, plan, local, result, next_offset, decoder)
        }
        Some(QuickFused::AddLenList { store_slot, local, global_index, next_offset }) => {
            let Some(len_fn) = global_value(instance, frame, code, global_index as usize) else { return Ok(false); };
            if unsafe { len_fn.as_ref() }.ty() != instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin") {
                return Ok(false);
            }
            // SAFETY: 类型刚确认。
            if unsafe { &*len_fn.as_ptr().cast::<crate::BuiltinFunctionObject>() }.name() != "len" {
                return Ok(false);
            }
            let Some(result) = apply_add(local, 1) else { return Ok(false); };
            store_loop_item(instance, frame, store_slot, result)?;
            finish_quick(instance, frame, plan, local, result, next_offset, decoder)
        }
        None => Ok(false),
    }
}

fn store_loop_item(
    instance: &Instance,
    frame: &Frame,
    store_slot: u32,
    result: NonNull<Header>,
) -> Result<(), ExecError> {
    let item = frame.pop_fast();
    match frame.set_local(store_slot as usize, Some(item)) {
        Ok(previous) => {
            if let Some(previous) = previous {
                unsafe { instance.release_object(previous.as_ptr()) };
            }
            Ok(())
        }
        Err(error) => {
            unsafe { instance.release_object(item.as_ptr()) };
            unsafe { instance.release_object(result.as_ptr()) };
            Err(ExecError::Frame(error))
        }
    }
}

fn finish_quick(
    instance: &Instance,
    frame: &Frame,
    plan: &crate::code::QuickPlan,
    local: u32,
    result: NonNull<Header>,
    next_offset: usize,
    decoder: &mut crate::decode::Decoder,
) -> Result<bool, ExecError> {
    match frame.set_local(local as usize, Some(result)) {
        Ok(previous) => {
            if let Some(previous) = previous {
                unsafe { instance.release_object(previous.as_ptr()) };
            }
            plan.hits.set(plan.hits.get() + 1);
            decoder.set_position(next_offset);
            Ok(true)
        }
        Err(error) => {
            unsafe { instance.release_object(result.as_ptr()) };
            Err(ExecError::Frame(error))
        }
    }
}




fn global_value(
    instance: &Instance,
    frame: &Frame,
    code: &CodeObject,
    index: usize,
) -> Option<NonNull<Header>> {
    let name = code.name_at(index)?;
    let globals = frame.effective_globals()?;
    if let Some(value) = instance.dict_get(globals, name) {
        return Some(value);
    }
    instance.builtins().and_then(|builtins| instance.dict_get(builtins, name))
}





#[cfg(test)]
mod tests {
    use super::add_len_list_window_fits;

    /// **W4a-2 边界回归**：AddLenList 需要 8 条指令窗口；0..9 条短尾不得越界。
    #[test]
    fn add_len_list_short_tail_bounds() {
        for len in 0..=9 {
            for index in 0..=len {
                let fits = add_len_list_window_fits(len, index);
                assert_eq!(fits, index + 8 <= len, "len={len} index={index}");
            }
        }
    }
}
