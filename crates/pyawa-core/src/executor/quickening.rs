//! **W4a-1（round 323）**：`CodeObject` 私有执行计划与单条超指令 `ADD_CONST_LOCAL`。
//!
//! `co_code`/`dis` 不变；计划只在**执行器**内使用，守卫失败从首条原指令回落。

use crate::code::{BlockBody, BlockIterator, CodeObject, QuickBlock, QuickFused, QuickPlan};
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

/// `BINARY_OP` 的 `oparg` → `Some(true)`＝减法、`Some(false)`＝加法（其余运算给 `None`）。
fn binop_is_add_sub(oparg: u32) -> Option<bool> {
    let (name, _) = crate::opcode::get_nb_ops().get(oparg as usize)?;
    match *name {
        "NB_SUBTRACT" => Some(true),
        "NB_ADD" => Some(false),
        _ => None,
    }
}

enum Added { New(NonNull<Header>), InPlace(NonNull<Header>) }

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
    let mut decoded = vec![None; words];
    let mut entries = vec![None; words];
    let mut blocks = vec![None; words];
    let mut decoder = crate::decode::Decoder::new(code.code());
    let mut instructions = Vec::new();
    while let Ok(Some(instruction)) = decoder.next_instruction() {
        if instruction.offset < words {
            decoded[instruction.offset] = Some(instruction);
        }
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
    let load_attr = crate::opcode::opcode("LOAD_ATTR").map(|op| op as u8);
    let store_attr = crate::opcode::opcode("STORE_ATTR").map(|op| op as u8);
    let call_op = crate::opcode::opcode("CALL").map(|op| op as u8);
    let pop_top = crate::opcode::opcode("POP_TOP").map(|op| op as u8);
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
        entries[a.offset] = Some(QuickFused::AddConstLocalFromStoreLoad {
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
                                entries[a.offset] = Some(QuickFused::AddConstLocalFromStoreLoad {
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
        if (Some(a.opcode) != load_fast && Some(a.opcode) != load_fast_borrow)
            || Some(c.opcode) != binary
            || Some(d.opcode) != store_fast
        {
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
        entries[a.offset] = Some(QuickFused::AddConstLocal {
            local: a.oparg,
            amount,
            next_offset: d.offset + d.size,
        });
    }
    let load_global = crate::opcode::opcode("LOAD_GLOBAL").map(|op| op as u8);
    let load_borrow = crate::opcode::opcode("LOAD_FAST_BORROW").map(|op| op as u8);
    let load_fast_check = crate::opcode::opcode("LOAD_FAST_CHECK").map(|op| op as u8);
    let build_list = crate::opcode::opcode("BUILD_LIST").map(|op| op as u8);
    let call = crate::opcode::opcode("CALL").map(|op| op as u8);
    let is_add = |oparg: u32| {
        crate::opcode::get_nb_ops()
            .get(oparg as usize)
            .map(|(name, _)| name.ends_with("ADD"))
            .unwrap_or(false)
    };
    let after_for = |index: usize| index > 0 && instructions[index - 1].opcode == for_iter.unwrap_or(255);
    // ADD_ATTR_LOCAL / STORE_ATTR_CONST（attr 位置走 CodeObject Inline cache）
    for index in 0..instructions.len() {
        if index == 0 || instructions[index - 1].opcode != for_iter.unwrap_or(255) {
            continue;
        }
        let Some(body) = instructions.get(index..index + 6) else { continue; };
        if Some(body[0].opcode) == store_fast
            && (Some(body[1].opcode) == load_fast || Some(body[1].opcode) == load_borrow)
            && Some(body[2].opcode) == load_global
            && Some(body[3].opcode) == load_attr
            && Some(body[4].opcode) == binary
            && is_add(body[4].oparg)
            && Some(body[5].opcode) == store_fast
            && body[0].oparg != body[1].oparg
            && body[5].oparg == body[1].oparg
        {
            entries[body[0].offset] = Some(QuickFused::AddAttrLocal {
                store_slot: body[0].oparg,
                local: body[1].oparg,
                global_index: body[2].oparg >> 1,
                attr_index: body[3].oparg >> 1,
                attr_offset: body[3].offset,
                next_offset: body[5].offset + body[5].size,
            });
        }
        if let Some(body4) = instructions.get(index..index + 4) {
            if Some(body4[0].opcode) == store_fast
                && Some(body4[1].opcode) == load_small
                && Some(body4[2].opcode) == load_global
                && Some(body4[3].opcode) == store_attr
            {
                entries[body4[0].offset] = Some(QuickFused::StoreAttrConst {
                    store_slot: body4[0].oparg,
                    amount: body4[1].oparg as i64,
                    global_index: body4[2].oparg >> 1,
                    attr_index: body4[3].oparg,
                    attr_offset: body4[3].offset,
                    next_offset: body4[3].offset + body4[3].size,
                });
            }
        }
    }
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
            entries[body[0].offset] = Some(QuickFused::AddLenList {
                store_slot: body[0].oparg,
                local: body[1].oparg,
                global_index: body[2].oparg >> 1,
                next_offset: body[7].offset + body[7].size,
            });
        }
    }
    // **W4b-3**：FOR_ITER 入口的块融合（仅 AddConst body，直线、无异常表）。
    if code.exceptiontable().is_empty() {
        for index in 0..instructions.len() {
            if Some(instructions[index].opcode) != for_iter {
                continue;
            }
            let for_offset = instructions[index].offset;
            let mut end = None;
            for probe in index + 1..instructions.len() {
                if Some(instructions[probe].opcode) == crate::opcode::opcode("JUMP_BACKWARD").map(|op| op as u8)
                    && instructions[probe].jump_target() == Some(for_offset)
                {
                    end = Some(probe);
                    break;
                }
                if instructions[probe].jump_target().is_some() {
                    end = None;
                    break;
                }
            }
            let Some(end) = end else { continue; };
            let body = &instructions[index + 1..end];
            // 复用单指令 plan 的四种 body 形状，构造 FOR_ITER 块。
            let mut built: Option<(u32, BlockBody, BlockIterator)> = None;
            if body.len() >= 4
                && Some(body[0].opcode) == store_load
                && Some(body[2].opcode) == binary
                && is_add(body[2].oparg)
                && Some(body[3].opcode) == store_fast
                && body[3].oparg == (body[0].oparg & 0x0F)
                && (body[0].oparg >> 4) != (body[0].oparg & 0x0F)
            {
                if let Some(amount) = const_amount(instance, code, &body[1], load_small, load_const) {
                    built = Some((body[0].oparg >> 4, BlockBody::AddConst {
                        local: body[0].oparg & 0x0F,
                        amount,
                    }, BlockIterator::Range));
                }
            } else if body.len() >= 5
                && Some(body[0].opcode) == store_fast
                && (Some(body[1].opcode) == load_fast || Some(body[1].opcode) == load_borrow)
                && Some(body[3].opcode) == binary
                && is_add(body[3].oparg)
                && Some(body[4].opcode) == store_fast
                && body[4].oparg == body[1].oparg
                && body[0].oparg != body[1].oparg
            {
                if let Some(amount) = const_amount(instance, code, &body[2], load_small, load_const) {
                    built = Some((body[0].oparg, BlockBody::AddConst { local: body[1].oparg, amount }, BlockIterator::Range));
                }
            }
            // **W4b-5**：AddAttr 是 6 条形状（STORE_FAST; LOAD_FAST; LOAD_GLOBAL;
            // LOAD_ATTR; BINARY add; STORE_FAST），不能塞进上面 5 条的 else-if 条件里。
            if built.is_none() && body.len() >= 6
                && Some(body[0].opcode) == store_fast
                && (Some(body[1].opcode) == load_fast || Some(body[1].opcode) == load_borrow)
                && Some(body[2].opcode) == load_global
                && Some(body[3].opcode) == load_attr
                && Some(body[4].opcode) == binary
                && is_add(body[4].oparg)
                && Some(body[5].opcode) == store_fast
                && body[5].oparg == body[1].oparg
                && body[0].oparg != body[1].oparg
            {
                built = Some((body[0].oparg, BlockBody::AddAttr {
                    local: body[1].oparg,
                    global_index: body[2].oparg >> 1,
                    attr_index: body[3].oparg >> 1,
                    attr_offset: body[3].offset,
                }, BlockIterator::Range));
            }
            if built.is_none() && body.len() >= 8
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
                built = Some((body[0].oparg, BlockBody::AddLen {
                    local: body[1].oparg,
                    global_index: body[2].oparg >> 1,
                }, BlockIterator::Range));
            }
            if built.is_none() && body.len() >= 4
                && Some(body[0].opcode) == store_fast
                && Some(body[1].opcode) == load_small
                && Some(body[2].opcode) == load_global
                && Some(body[3].opcode) == store_attr
            {
                built = Some((body[0].oparg, BlockBody::StoreAttr {
                    global_index: body[2].oparg >> 1,
                    attr_index: body[3].oparg,
                    attr_offset: body[3].offset,
                }, BlockIterator::Range));
            }
            // **W6-7**：`total += loop_var`（list/tuple 迭代的单轮块融合）。
            if built.is_none() && body.len() >= 5
                && Some(body[0].opcode) == store_fast
                && (Some(body[1].opcode) == load_fast || Some(body[1].opcode) == load_borrow)
                && (Some(body[2].opcode) == load_fast || Some(body[2].opcode) == load_borrow)
                && body[2].oparg == body[0].oparg
                && Some(body[3].opcode) == binary
                && is_add(body[3].oparg)
                && Some(body[4].opcode) == store_fast
                && body[4].oparg == body[1].oparg
                && body[0].oparg != body[1].oparg
            {
                built = Some((body[0].oparg, BlockBody::AddLocal { local: body[1].oparg }, BlockIterator::ListTuple));
            }
            // **B**：`STORE; LOAD obj; LOAD_ATTR method|; CALL 0; POP_TOP`
            if built.is_none()
                && body.len() >= 5
                && Some(body[0].opcode) == store_fast
                && (Some(body[1].opcode) == load_fast
                    || Some(body[1].opcode) == load_borrow
                    || Some(body[1].opcode) == load_fast_check)
                && Some(body[2].opcode) == load_attr
                && body[2].oparg & 1 != 0
                && Some(body[3].opcode) == call
                && body[3].oparg == 0
                && Some(body[4].opcode) == pop_top
            {
                built = Some((
                    body[0].oparg,
                    BlockBody::CallMethodAttrGet {
                        object_local: body[1].oparg,
                        method_name_index: body[2].oparg >> 1,
                        method_attr_offset: body[2].offset,
                    },
                    BlockIterator::Range,
                ));
            }
            // **B**：`STORE i; LOAD obj; LOAD_ATTR method|; LOAD i; CALL 1; POP_TOP`
            if built.is_none()
                && body.len() >= 6
                && Some(body[0].opcode) == store_fast
                && (Some(body[1].opcode) == load_fast
                    || Some(body[1].opcode) == load_borrow
                    || Some(body[1].opcode) == load_fast_check)
                && Some(body[2].opcode) == load_attr
                && body[2].oparg & 1 != 0
                && (Some(body[3].opcode) == load_fast
                    || Some(body[3].opcode) == load_borrow
                    || Some(body[3].opcode) == load_fast_check)
                && Some(body[4].opcode) == call
                && body[4].oparg == 1
                && Some(body[5].opcode) == pop_top
            {
                let arg_local = body[3].oparg;
                built = Some((
                    body[0].oparg,
                    BlockBody::CallMethodAttrSet {
                        object_local: body[1].oparg,
                        arg_is_loop_var: arg_local == body[0].oparg,
                        arg_local,
                        method_name_index: body[2].oparg >> 1,
                        method_attr_offset: body[2].offset,
                    },
                    BlockIterator::Range,
                ));
            }
            // **B**：`STORE; LOAD_GLOBAL fn|; CALL 0; POP_TOP`
            if built.is_none()
                && body.len() >= 4
                && Some(body[0].opcode) == store_fast
                && Some(body[1].opcode) == load_global
                && body[1].oparg & 1 != 0
                && Some(body[2].opcode) == call
                && body[2].oparg == 0
                && Some(body[3].opcode) == pop_top
            {
                built = Some((
                    body[0].oparg,
                    BlockBody::CallGlobalAdd1 {
                        global_name_index: body[1].oparg >> 1,
                    },
                    BlockIterator::Range,
                ));
            }
            if let Some((store_slot, body, iterator)) = built {
                let body_offset = instructions.get(index + 1).map(|instruction| instruction.offset).unwrap_or(0);
                blocks[for_offset] = Some(QuickBlock { store_slot, body, iterator, body_offset });
            }
        }
    }
    // **W8-3**：`LOAD_FAST_BORROW local; LOAD_ATTR 名` 直读融合（非取方法位）。
    for index in 0..instructions.len().saturating_sub(1) {
        let a = &instructions[index];
        let b = &instructions[index + 1];
        if (Some(a.opcode) != load_fast && Some(a.opcode) != load_fast_borrow)
            || Some(b.opcode) != load_attr
            || b.oparg & 1 != 0
            || entries[a.offset].is_some()
        {
            continue;
        }
        // 不能从第二条指令中间跳进来。
        let b_is_target = instructions
            .iter()
            .any(|probe| probe.jump_target() == Some(b.offset));
        if b_is_target {
            continue;
        }
        entries[a.offset] = Some(QuickFused::LoadAttrLocal {
            local: a.oparg as u32,
            attr_index: (b.oparg >> 1) as u32,
            attr_offset: b.offset,
            next_offset: b.offset + b.size,
        });
    }
    // **W8-4**：`LOAD_FAST_BORROW local; LOAD_SMALL_INT c; STORE_ATTR 名` 直写。
    for index in 0..instructions.len().saturating_sub(2) {
        let a = &instructions[index];
        let b = &instructions[index + 1];
        let c = &instructions[index + 2];
        if (Some(a.opcode) != load_fast && Some(a.opcode) != load_fast_borrow)
            || Some(b.opcode) != load_small
            || Some(c.opcode) != store_attr
            || entries[a.offset].is_some()
        {
            continue;
        }
        let b_is_target = instructions
            .iter()
            .any(|probe| probe.jump_target() == Some(b.offset) || probe.jump_target() == Some(c.offset));
        if b_is_target {
            continue;
        }
        entries[a.offset] = Some(QuickFused::StoreAttrLocalConst {
            local: a.oparg as u32,
            amount: b.oparg as i64,
            attr_index: c.oparg as u32,
            attr_offset: c.offset,
            next_offset: c.offset + c.size,
        });
    }
    // **B**：`LOAD_FAST_BORROW obj; LOAD_ATTR method|; CALL 0 [; POP_TOP]` → AttrGet 融合。
    for index in 0..instructions.len().saturating_sub(2) {
        let a = &instructions[index];
        let b = &instructions[index + 1];
        let c = &instructions[index + 2];
        if (Some(a.opcode) != load_fast && Some(a.opcode) != load_fast_borrow)
            || Some(b.opcode) != load_attr
            || b.oparg & 1 == 0
            || Some(c.opcode) != call_op
            || c.oparg != 0
            || entries[a.offset].is_some()
        {
            continue;
        }
        let mid_is_target = instructions.iter().any(|probe| {
            probe.jump_target() == Some(b.offset) || probe.jump_target() == Some(c.offset)
        });
        if mid_is_target {
            continue;
        }
        let mut next_offset = c.offset + c.size;
        let mut discard = false;
        if let Some(d) = instructions.get(index + 3) {
            if Some(d.opcode) == pop_top
                && !instructions.iter().any(|probe| probe.jump_target() == Some(d.offset))
            {
                next_offset = d.offset + d.size;
                discard = true;
            }
        }
        entries[a.offset] = Some(QuickFused::CallMethodAttrGet {
            local: a.oparg as u32,
            method_name_index: (b.oparg >> 1) as u32,
            method_attr_offset: b.offset,
            next_offset,
            discard,
        });
    }
    // **B**：`LOAD_FAST_BORROW obj; LOAD_ATTR method|; LOAD_FAST arg; CALL 1 [; POP_TOP]` → AttrSet。
    for index in 0..instructions.len().saturating_sub(3) {
        let a = &instructions[index];
        let b = &instructions[index + 1];
        let c = &instructions[index + 2];
        let d = &instructions[index + 3];
        if (Some(a.opcode) != load_fast && Some(a.opcode) != load_fast_borrow)
            || Some(b.opcode) != load_attr
            || b.oparg & 1 == 0
            || (Some(c.opcode) != load_fast && Some(c.opcode) != load_fast_borrow)
            || Some(d.opcode) != call_op
            || d.oparg != 1
            || entries[a.offset].is_some()
        {
            continue;
        }
        let mid_is_target = instructions.iter().any(|probe| {
            probe.jump_target() == Some(b.offset)
                || probe.jump_target() == Some(c.offset)
                || probe.jump_target() == Some(d.offset)
        });
        if mid_is_target {
            continue;
        }
        let mut next_offset = d.offset + d.size;
        let mut discard = false;
        if let Some(e) = instructions.get(index + 4) {
            if Some(e.opcode) == pop_top
                && !instructions.iter().any(|probe| probe.jump_target() == Some(e.offset))
            {
                next_offset = e.offset + e.size;
                discard = true;
            }
        }
        entries[a.offset] = Some(QuickFused::CallMethodAttrSet {
            local: a.oparg as u32,
            arg_local: c.oparg as u32,
            method_name_index: (b.oparg >> 1) as u32,
            method_attr_offset: b.offset,
            next_offset,
            discard,
        });
    }
    // **B**：`LOAD_GLOBAL fn|; CALL 0 [; POP_TOP]` → GlobalAdd1 融合。
    for index in 0..instructions.len().saturating_sub(1) {
        let a = &instructions[index];
        let b = &instructions[index + 1];
        if Some(a.opcode) != load_global
            || a.oparg & 1 == 0
            || Some(b.opcode) != call_op
            || b.oparg != 0
            || entries[a.offset].is_some()
        {
            continue;
        }
        if instructions
            .iter()
            .any(|probe| probe.jump_target() == Some(b.offset))
        {
            continue;
        }
        let mut next_offset = b.offset + b.size;
        let mut discard = false;
        if let Some(c) = instructions.get(index + 2) {
            if Some(c.opcode) == pop_top
                && !instructions.iter().any(|probe| probe.jump_target() == Some(c.offset))
            {
                next_offset = c.offset + c.size;
                discard = true;
            }
        }
        entries[a.offset] = Some(QuickFused::CallGlobalAdd1 {
            global_name_index: (a.oparg >> 1) as u32,
            next_offset,
            discard,
        });
    }
    // **B2**：`LOAD_FAST[_BORROW] x; const; BINARY_OP add|sub | COMPARE_OP` 三段融合；
    // `LOAD_GLOBAL fn|; LOAD_FAST[_BORROW] x; const; BINARY_OP; CALL 1` 五段融合。
    // 只命中"实参两侧都是精确 int"的形态（探针失败回落原指令 ⇒ 语义只在通用处理里）。
    let compare_op = crate::opcode::opcode("COMPARE_OP").map(|op| op as u8);
    let mut jump_targets: Vec<usize> = instructions
        .iter()
        .filter_map(|probe| probe.jump_target())
        .collect();
    jump_targets.sort_unstable();
    let is_target = |offset: usize| jump_targets.binary_search(&offset).is_ok();
    for index in 0..instructions.len().saturating_sub(4) {
        let (a, b, c, d, e) = (
            &instructions[index],
            &instructions[index + 1],
            &instructions[index + 2],
            &instructions[index + 3],
            &instructions[index + 4],
        );
        if Some(a.opcode) != load_global
            || a.oparg & 1 == 0
            || (Some(b.opcode) != load_fast && Some(b.opcode) != load_fast_borrow)
            || (Some(c.opcode) != load_small && Some(c.opcode) != load_const)
            || Some(d.opcode) != binary
            || Some(e.opcode) != call_op
            || e.oparg != 1
            || entries[a.offset].is_some()
        {
            continue;
        }
        if is_target(b.offset) || is_target(c.offset) || is_target(d.offset) || is_target(e.offset) {
            continue;
        }
        let Some(amount) = const_amount(instance, code, c, load_small, load_const) else { continue; };
        let Some(subtract) = binop_is_add_sub(d.oparg) else { continue; };
        entries[a.offset] = Some(QuickFused::CallGlobalLocalConst {
            global_index: a.oparg >> 1,
            local: b.oparg,
            amount,
            subtract,
            call_opcode: e.opcode,
            next_offset: e.offset + e.size,
        });
    }
    for index in 0..instructions.len().saturating_sub(2) {
        let (a, b, c) = (
            &instructions[index],
            &instructions[index + 1],
            &instructions[index + 2],
        );
        if (Some(a.opcode) != load_fast && Some(a.opcode) != load_fast_borrow)
            || (Some(b.opcode) != load_small && Some(b.opcode) != load_const)
            || entries[a.offset].is_some()
        {
            continue;
        }
        if is_target(b.offset) || is_target(c.offset) {
            continue;
        }
        let Some(amount) = const_amount(instance, code, b, load_small, load_const) else { continue; };
        let next_offset = c.offset + c.size;
        if Some(c.opcode) == binary {
            let Some(subtract) = binop_is_add_sub(c.oparg) else { continue; };
            entries[a.offset] = Some(QuickFused::LocalBinConst {
                local: a.oparg,
                amount,
                subtract,
                next_offset,
            });
        } else if Some(c.opcode) == compare_op {
            let cmp_index = c.oparg >> 5;
            if cmp_index as usize >= crate::opcode::get_cmp_op().len() {
                continue;
            }
            entries[a.offset] = Some(QuickFused::CompareLocalConst {
                local: a.oparg,
                amount,
                cmp_index,
                next_offset,
            });
        }
    }
    let has_any = entries.iter().any(Option::is_some) || blocks.iter().any(Option::is_some);
    let attr_slots = (0..words).map(|_| core::cell::Cell::new(None)).collect();
    let global_slots = (0..code.name_count()).map(|_| core::cell::Cell::new(None)).collect();
    code.install_quick_plan(QuickPlan { decoded, entries, has_blocks: blocks.iter().any(Option::is_some), blocks, attr_slots, global_slots, has_any, hits: core::cell::Cell::new(0) });
}

/// **W4b-2c**：普通 `LOAD_ATTR` 的 CodeObject 级形状缓存**命中检查**（只读，不建缓存）。
pub(crate) fn attr_read_hit(
    instance: &Instance,
    plan: &QuickPlan,
    offset: usize,
    object: NonNull<Header>,
    name: &str,
) -> Option<NonNull<Header>> {
    let mapping = crate::executor::protocol::instance_attributes(instance, object)?;
    let ty = instance.type_of(object);
    // 只对精确 dict 做位置读；自定义映射/子类走原协议。
    if !instance.hot_type_is(HotId::Dict, instance.type_of(mapping)) {
        return None;
    }
    let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
    let ic = plan.attr_slots.get(offset).and_then(|slot| slot.get())?;
    if ic.kind != 1
        || ic.type_address != ty.as_ptr() as usize
        || ic.type_version != instance.type_version()
    {
        return None;
    }
    // **W5-2**：位置缓存不绑实例 dict；用键名兜底，跨实例/跨调用也能命中。
    let (key, value) = dict.entry(ic.position)?;
    if key.as_ptr() as usize == ic.key_address || instance.text_of(key) == Some(name) {
        Some(value)
    } else {
        None
    }
}

/// **W4b-2c**：普通 `STORE_ATTR` 的 CodeObject 级形状缓存**命中执行**。
///
/// 成功后 `value` 的引用已经交给 dict 或已归还；失败返回 `None`，`value` 仍归调用方。
pub(crate) fn attr_write_hit(
    instance: &Instance,
    plan: &QuickPlan,
    offset: usize,
    object: NonNull<Header>,
    name: &str,
    value: NonNull<Header>,
) -> Option<()> {
    if instance.is_type_object(object) {
        return None;
    }
    let ty = instance.type_of(object);
    let mapping = crate::executor::protocol::instance_attributes(instance, object)?;
    if !instance.hot_type_is(HotId::Dict, instance.type_of(mapping)) {
        return None;
    }
    let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
    let ic = plan.attr_slots.get(offset).and_then(|slot| slot.get())?;
    if ic.kind != 2
        || ic.type_address != ty.as_ptr() as usize
        || ic.type_version != instance.type_version()
    {
        return None;
    }
    let (key, current) = dict.entry(ic.position)?;
    if key.as_ptr() as usize != ic.key_address && instance.text_of(key) != Some(name) {
        return None;
    }
    if current == value {
        // SAFETY: 调用方交来的新引用，这里没有写 dict。
        unsafe { instance.release_object(value.as_ptr()) };
        return Some(());
    }
    let replaced = dict.set_value_at(ic.position, value);
    if let Some(old) = replaced {
        // SAFETY: 旧值由 dict 交出。
        unsafe { instance.release_object(old.as_ptr()) };
    }
    Some(())
}

/// **W5-3**：普通 `LOAD_NAME` 的命名空间位置缓存命中（仅精确 dict）。
pub(crate) fn name_read_hit(
    instance: &Instance,
    frame: &Frame,
    plan: &QuickPlan,
    offset: usize,
    name: &str,
) -> Option<NonNull<Header>> {
    let namespace = frame.namespace()?;
    if !instance.hot_type_is(HotId::Dict, instance.type_of(namespace)) {
        return None;
    }
    let dict = unsafe { &*namespace.as_ptr().cast::<crate::DictObject>() };
    let ic = plan.attr_slots.get(offset).and_then(|slot| slot.get())?;
    if ic.kind != 3 {
        return None;
    }
    let (key, value) = dict.entry(ic.position)?;
    (key.as_ptr() as usize == ic.key_address || instance.text_of(key) == Some(name)).then_some(value)
}

/// **W5-3**：普通 `STORE_NAME` 的已有键位置写；成功表示 value 已交出/归还。
pub(crate) fn name_write_hit(
    instance: &Instance,
    frame: &Frame,
    plan: &QuickPlan,
    offset: usize,
    name: &str,
    value: NonNull<Header>,
) -> bool {
    let Some(namespace) = frame.namespace() else { return false; };
    if !instance.hot_type_is(HotId::Dict, instance.type_of(namespace)) {
        return false;
    }
    let dict = unsafe { &*namespace.as_ptr().cast::<crate::DictObject>() };
    let Some(ic) = plan.attr_slots.get(offset).and_then(|slot| slot.get()) else {
        return false;
    };
    if ic.kind != 4 {
        return false;
    }
    let Some((key, _)) = dict.entry(ic.position) else { return false; };
    if key.as_ptr() as usize != ic.key_address && instance.text_of(key) != Some(name) {
        return false;
    }
    let replaced = dict.set_value_at(ic.position, value);
    if let Some(old) = replaced {
        // SAFETY: 旧值由 dict 交出。
        unsafe { instance.release_object(old.as_ptr()) };
    }
    true
}

/// 记一条 `LOAD_NAME`（kind=3）/`STORE_NAME`（kind=4）位置缓存。
pub(crate) fn remember_name(
    instance: &Instance,
    frame: &Frame,
    plan: &QuickPlan,
    offset: usize,
    kind: u8,
    name: &str,
) {
    let Some(namespace) = frame.namespace() else { return; };
    if !instance.hot_type_is(HotId::Dict, instance.type_of(namespace)) {
        return;
    }
    let dict = unsafe { &*namespace.as_ptr().cast::<crate::DictObject>() };
    let Some(position) = instance.dict_position_by_name_public(namespace, name) else { return; };
    let Some((key, _)) = dict.entry(position) else { return; };
    if let Some(slot) = plan.attr_slots.get(offset) {
        slot.set(Some(crate::code::AttrInline {
            kind,
            type_address: 0,
            type_version: 0,
            mapping_address: namespace.as_ptr() as usize,
            keys_version: dict.version(),
            position,
            key_address: key.as_ptr() as usize,
            value_address: 0,
        }));
    }
}

/// 尝试执行当前偏移的融合项；返回 `true` 表示已消费本组并推进 decoder。
fn fast_attr_read(
    instance: &Instance,
    _code: &CodeObject,
    plan: &crate::code::QuickPlan,
    object: NonNull<Header>,
    name: &str,
    attr_offset: usize,
) -> Option<NonNull<Header>> {
    let mapping = crate::executor::protocol::instance_attributes(instance, object)?;
    let ty = instance.type_of(object);
    let type_address = ty.as_ptr() as usize;
    let version = instance.type_version();
    let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
    if let Some(ic) = plan.attr_slots.get(attr_offset).and_then(|slot| slot.get()) {
        if ic.kind == 1
            && ic.type_address == type_address
            && ic.type_version == version
            && ic.mapping_address == mapping.as_ptr() as usize
            && ic.keys_version == dict.version()
        {
            if let Some((key, value)) = dict.entry(ic.position) {
                if key.as_ptr() as usize == ic.key_address {
                    return Some(value);
                }
            }
        }
    }
    if instance.is_type_object(object) {
        return None;
    }
    if instance
        .type_lookup_owner(ty, "__getattribute__")
        .is_some_and(|(owner, _)| !instance.hot_type(HotId::Object).is_some_and(|object| object == owner))
        || instance.type_lookup(ty, "__getattr__").is_some()
        || instance.type_lookup(ty, name).is_some()
    {
        return None;
    }
    let value = instance.dict_get(mapping, name)?;
    if let Some(position) = instance.dict_position_by_name_public(mapping, name) {
        let key_address = dict.entry(position).map(|(key, _)| key.as_ptr() as usize).unwrap_or(0);
        if let Some(slot) = plan.attr_slots.get(attr_offset) {
            slot.set(Some(crate::code::AttrInline {
                kind: 1,
                type_address,
                type_version: version,
                mapping_address: mapping.as_ptr() as usize,
                keys_version: dict.version(),
                position,
                key_address,
                value_address: 0,
            }));
        }
    }
    Some(value)
}

fn fast_attr_write(
    instance: &Instance,
    _code: &CodeObject,
    plan: &crate::code::QuickPlan,
    object: NonNull<Header>,
    name: &str,
    value: NonNull<Header>,
    attr_offset: usize,
) -> bool {
    if instance.is_type_object(object) {
        return false;
    }
    let ty = instance.type_of(object);
    let type_address = ty.as_ptr() as usize;
    let version = instance.type_version();
    let Some(mapping) = crate::executor::protocol::instance_attributes(instance, object) else { return false; };
    let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
    if let Some(ic) = plan.attr_slots.get(attr_offset).and_then(|slot| slot.get()) {
        if ic.kind == 2
            && ic.type_address == type_address
            && ic.type_version == version
            && ic.mapping_address == mapping.as_ptr() as usize
            && ic.keys_version == dict.version()
        {
            if let Some((key, current)) = dict.entry(ic.position) {
                if key.as_ptr() as usize == ic.key_address {
                    if current == value {
                        unsafe { instance.release_object(value.as_ptr()) };
                        return true;
                    }
                    let replaced = dict.set_value_at(ic.position, value);
                    if let Some(old) = replaced {
                        unsafe { instance.release_object(old.as_ptr()) };
                    }
                    return true;
                }
            }
        }
    }
    if instance
        .type_lookup_owner(ty, "__setattr__")
        .is_some_and(|(owner, _)| !instance.hot_type(HotId::Object).is_some_and(|object| object == owner))
        || instance.type_lookup(ty, name).is_some()
    {
        return false;
    }
    if let Some(position) = instance.dict_position_by_name_public(mapping, name) {
        let replaced = dict.set_value_at(position, value);
        if let Some(old) = replaced {
            unsafe { instance.release_object(old.as_ptr()) };
        }
        if let Some(slot) = plan.attr_slots.get(attr_offset) {
            let key_address = dict.entry(position).map(|(key, _)| key.as_ptr() as usize).unwrap_or(0);
            slot.set(Some(crate::code::AttrInline {
                kind: 2,
                type_address,
                type_version: version,
                mapping_address: mapping.as_ptr() as usize,
                keys_version: dict.version(),
                position,
                key_address,
                value_address: value.as_ptr() as usize,
            }));
        }
        true
    } else {
        instance.dict_set(mapping, name, value);
        let position = instance.dict_position_by_name_public(mapping, name);
        if let Some(position) = position {
            if let Some(slot) = plan.attr_slots.get(attr_offset) {
                let key_address = dict.entry(position).map(|(key, _)| key.as_ptr() as usize).unwrap_or(0);
                slot.set(Some(crate::code::AttrInline {
                    kind: 2,
                    type_address,
                    type_version: version,
                    mapping_address: mapping.as_ptr() as usize,
                    keys_version: dict.version(),
                    position,
                    key_address,
                    value_address: value.as_ptr() as usize,
                }));
            }
        }
        true
    }
}

/// **W4b-3**：`FOR_ITER` 入口块融合：推进一轮＋写循环变量＋单轮 AddConst body，
/// 成功则 decoder 回到 `FOR_ITER`，每轮仍只付一次分派/中断/配额检查。
pub(crate) fn try_block(
    instance: &Instance,
    frame: &Frame,
    code: &CodeObject,
    plan: &QuickPlan,
    offset: usize,
    decoder: &mut crate::decode::Decoder,
) -> Result<bool, ExecError> {
    let Some(block) = plan.blocks.get(offset).and_then(|block| block.as_ref()) else {
        return Ok(false);
    };
    if frame.trace_active() || frame.has_suspension() || instance.memory_limit() != 0 {
        return Ok(false);
    }
    let iterator = frame.peek_fast(instance);
    let ty = instance.type_of(iterator);
    let is_range = instance.hot_type_is(HotId::RangeIterator, ty)
        || instance.hot_type_is(HotId::LongRangeIterator, ty);
    let is_list_tuple = instance.hot_type_is(HotId::ListIterator, ty)
        || instance.hot_type_is(HotId::TupleIterator, ty);
    match block.iterator {
        BlockIterator::Range => {
            if !is_range {
                return Ok(false);
            }
            let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
            let crate::builtin_objects::ItStateKind::Islice { stop, position, step, .. } = state.kind() else {
                return Ok(false);
            };
            if step != 1 || stop <= position {
                return Ok(false);
            }
        }
        BlockIterator::ListTuple => {
            if !is_list_tuple {
                return Ok(false);
            }
        }
    }
    // **B**：极简 CALL 块走独立原生推进（可整段跳过无副作用读／合并写／一次加 remaining）。
    if matches!(
        block.body,
        BlockBody::CallMethodAttrGet { .. }
            | BlockBody::CallMethodAttrSet { .. }
            | BlockBody::CallGlobalAdd1 { .. }
    ) {
        return try_native_simple_call_block(instance, frame, code, plan, block, offset, decoder);
    }
    let mut local_result: Option<(u32, i64, NonNull<Header>)> = None;
    let mut local_native: Option<(u32, i64, i64)> = None;
    let mut add_local: Option<(u32, i64, NonNull<Header>)> = None;
    let mut same_attr = false;
    match block.body {
        BlockBody::CallMethodAttrGet { .. }
        | BlockBody::CallMethodAttrSet { .. }
        | BlockBody::CallGlobalAdd1 { .. } => unreachable!("上面已分流"),
        BlockBody::AddConst { local, amount } => {
            let Some(pointer) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(current) = is_exact_int(instance, pointer) else { return Ok(false); };
            let Some(value) = current.checked_add(amount) else { return Ok(false); };
            local_result = Some((local, value, pointer));
            local_native = Some((local, current, amount));
        }
        BlockBody::AddLen { local, global_index } => {
            let Some(len_fn) = global_value(instance, frame, code, plan, global_index as usize) else { return Ok(false); };
            if unsafe { len_fn.as_ref() }.ty() != instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin") {
                return Ok(false);
            }
            // SAFETY: 类型刚确认。
            if unsafe { &*len_fn.as_ptr().cast::<crate::BuiltinFunctionObject>() }.name() != "len" {
                return Ok(false);
            }
            let Some(pointer) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(current) = is_exact_int(instance, pointer) else { return Ok(false); };
            let Some(value) = current.checked_add(1) else { return Ok(false); };
            local_result = Some((local, value, pointer));
            local_native = Some((local, current, 1));
        }
        BlockBody::AddAttr { local, global_index, attr_index, attr_offset } => {
            let Some(object) = global_value(instance, frame, code, plan, global_index as usize) else { return Ok(false); };
            let Some(name) = code.name_at(attr_index as usize) else { return Ok(false); };
            let Some(attr) = fast_attr_read(instance, code, plan, object, name, attr_offset) else { return Ok(false); };
            let Some(attr) = is_exact_int(instance, attr) else { return Ok(false); };
            let Some(pointer) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(current) = is_exact_int(instance, pointer) else { return Ok(false); };
            let Some(value) = current.checked_add(attr) else { return Ok(false); };
            local_result = Some((local, value, pointer));
            local_native = Some((local, current, attr));
        }
        BlockBody::AddLocal { local } => {
            let Some(pointer) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(current) = is_exact_int(instance, pointer) else { return Ok(false); };
            add_local = Some((local, current, pointer));
        }
        BlockBody::StoreAttr { global_index, attr_index, attr_offset } => {
            let Some(object) = global_value(instance, frame, code, plan, global_index as usize) else { return Ok(false); };
            let Some(name) = code.name_at(attr_index as usize) else { return Ok(false); };
            let _ = name;
            let Some(ic) = plan.attr_slots.get(attr_offset).and_then(|slot| slot.get()) else { return Ok(false); };
            if ic.kind != 2 {
                return Ok(false);
            }
            let Some(mapping) = crate::executor::protocol::instance_attributes(instance, object) else { return Ok(false); };
            if ic.type_address != instance.type_of(object).as_ptr() as usize
                || ic.type_version != instance.type_version()
                || ic.mapping_address != mapping.as_ptr() as usize
            {
                return Ok(false);
            }
            let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
            if dict.version() != ic.keys_version {
                return Ok(false);
            }
            let Some((key, current)) = dict.entry(ic.position) else { return Ok(false); };
            if key.as_ptr() as usize != ic.key_address || current.as_ptr() as usize != ic.value_address {
                return Ok(false);
            }
            same_attr = true;
        }
    }
    // **W4b-5**：一次 try_block 尽量跑完剩余 range 循环；不满足时回落到下面的单轮路径。
    if block.iterator == BlockIterator::Range
        && try_native_block(instance, frame, plan, block, offset, decoder, local_native)?
    {
        return Ok(true);
    }
    // 所有判断都已完成：从这里开始推进迭代器。
    let advanced = match block.iterator {
        BlockIterator::Range => crate::executor::iter_advance::advance_islice(instance, iterator, 0, 0)?,
        BlockIterator::ListTuple => crate::executor::iter_advance::advance_iterator_at(instance, iterator, 0, 0)?,
    };
    let Some(item) = advanced else { return Ok(false); };
    if let Some((local, current, pointer)) = add_local {
        // item 不是精确 int / 溢出 ⇒ 把 item 压回，按原 body 从 STORE_FAST 执行。
        let value = match is_exact_int(instance, item).and_then(|item_int| current.checked_add(item_int)) {
            Some(value) => value,
            None => {
                if let Err(error) = frame.push(item) {
                    unsafe { instance.release_object(item.as_ptr()) };
                    return Err(error.into());
                }
                decoder.set_position(block.body_offset);
                return Ok(true);
            }
        };
        // **W7-3**：`total` 还是独占的小整数 ⇒ 原地加，省每轮 alloc/release。
        let mutated = instance.mutate_int_in_place(pointer, current, value);
        match frame.set_local(block.store_slot as usize, Some(item)) {
            Ok(previous) => {
                if let Some(previous) = previous {
                    unsafe { instance.release_object(previous.as_ptr()) };
                }
            }
            Err(error) => {
                unsafe { instance.release_object(item.as_ptr()) };
                return Err(ExecError::Frame(error));
            }
        }
        if mutated {
            plan.hits.set(plan.hits.get() + 1);
            decoder.set_position(offset);
            return Ok(true);
        }
        let result = instance.new_int(value);
        match frame.set_local(local as usize, Some(result)) {
            Ok(previous) => {
                if let Some(previous) = previous {
                    unsafe { instance.release_object(previous.as_ptr()) };
                }
                plan.hits.set(plan.hits.get() + 1);
                decoder.set_position(offset);
                return Ok(true);
            }
            Err(error) => {
                unsafe { instance.release_object(result.as_ptr()) };
                return Err(ExecError::Frame(error));
            }
        }
    }
    match frame.set_local(block.store_slot as usize, Some(item)) {
        Ok(previous) => {
            if let Some(previous) = previous {
                unsafe { instance.release_object(previous.as_ptr()) };
            }
        }
        Err(error) => {
            unsafe { instance.release_object(item.as_ptr()) };
            return Err(ExecError::Frame(error));
        }
    }
    if same_attr {
        plan.hits.set(plan.hits.get() + 1);
        decoder.set_position(offset);
        return Ok(true);
    }
    let Some((local, value, pointer)) = local_result else { return Ok(false); };
    let current = match is_exact_int(instance, pointer) { Some(current) => current, None => return Ok(false) };
    let added = if instance.mutate_int_in_place(pointer, current, value) {
        Added::InPlace(pointer)
    } else {
        Added::New(instance.new_int(value))
    };
    finish_quick(instance, frame, plan, local, added, offset, decoder)
}

/// **B**：`for` + 极简方法／全局调用的原生推进。
///
/// 每轮核对类型版本和函数指针；中途换方法或全局就停，把剩余迭代交回解释器。
/// 丢弃的 AttrGet 先调用一次确认无副作用，其后只推进迭代器。
/// AttrSet(循环变量) 与 GlobalAdd1 每一轮都真调用。
fn try_native_simple_call_block(
    instance: &Instance,
    frame: &Frame,
    code: &CodeObject,
    plan: &QuickPlan,
    block: &QuickBlock,
    offset: usize,
    decoder: &mut crate::decode::Decoder,
) -> Result<bool, ExecError> {
    if instance.has_pending_releases() || instance.has_deferred_gc() {
        return Ok(false);
    }
    if frame.slot_kind(block.store_slot as usize) != crate::code::SlotKind::Local {
        return Ok(false);
    }
    let iterator = frame.peek_fast(instance);
    if !instance.hot_type_is(HotId::RangeIterator, instance.type_of(iterator))
        && !instance.hot_type_is(HotId::LongRangeIterator, instance.type_of(iterator))
    {
        return Ok(false);
    }
    let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
    let crate::builtin_objects::ItStateKind::Islice {
        inner,
        start,
        position,
        stop,
        step,
    } = state.kind()
    else {
        return Ok(false);
    };
    if start != 0 || step != 1 || stop < 0 {
        return Ok(false);
    }
    if !instance.hot_type_is(HotId::Count, instance.type_of(inner)) {
        return Ok(false);
    }
    let counter = unsafe { &*inner.as_ptr().cast::<crate::builtin_objects::CountIteratorObject>() };
    if counter.step() != 1 {
        return Ok(false);
    }
    let bound = start.max(stop);
    if position >= bound {
        return Ok(false);
    }

    // 每轮只做版本／函数指针核对。类型被改（含循环中途换方法）立刻停，把剩余迭代交回解释器。
    let version = instance.type_version();
    let mut pos = position;
    let mut count_value = counter.current();
    let mut ran = 0u64;
    let mut last_value: Option<i64> = None;

    let commit = |pos: i64, count_value: i64, last_value: Option<i64>| -> Result<(), ExecError> {
        if let Some(last) = last_value {
            bind_loop_last(
                instance,
                frame,
                block.store_slot,
                Some((last, !is_small_int(last))),
            )?;
        }
        counter.set_current(count_value);
        state.set_kind(crate::builtin_objects::ItStateKind::Islice {
            inner,
            start,
            position: pos,
            stop,
            step,
        });
        Ok(())
    };

    match block.body {
        BlockBody::CallMethodAttrGet {
            object_local,
            method_name_index,
            method_attr_offset,
        } => {
            let Some(object) = frame.local_plain(object_local as usize) else {
                return Ok(false);
            };
            let Some(method_name) = code.name_at(method_name_index as usize) else {
                return Ok(false);
            };
            let Some(function) =
                resolve_type_method(instance, plan, object, method_name, method_attr_offset)
            else {
                return Ok(false);
            };
            let function_ptr = function.as_ptr() as usize;
            match crate::executor::call::try_simple_function_body(
                instance,
                function,
                Some(object),
                None,
            ) {
                Some(Ok(value)) => unsafe { instance.release_object(value.as_ptr()) },
                Some(Err(error)) => return Err(error),
                None => return Ok(false),
            }
            while pos < bound {
                if instance.type_version() != version {
                    break;
                }
                let Some(still) =
                    resolve_type_method(instance, plan, object, method_name, method_attr_offset)
                else {
                    break;
                };
                if still.as_ptr() as usize != function_ptr {
                    break;
                }
                let Some(next_count) = count_value.checked_add(1) else {
                    break;
                };
                last_value = Some(count_value);
                pos += 1;
                count_value = next_count;
                ran += 1;
            }
        }
        BlockBody::CallMethodAttrSet {
            object_local,
            arg_is_loop_var,
            method_name_index,
            method_attr_offset,
            ..
        } => {
            if !arg_is_loop_var {
                return Ok(false);
            }
            let Some(object) = frame.local_plain(object_local as usize) else {
                return Ok(false);
            };
            let Some(method_name) = code.name_at(method_name_index as usize) else {
                return Ok(false);
            };
            let Some(function) =
                resolve_type_method(instance, plan, object, method_name, method_attr_offset)
            else {
                return Ok(false);
            };
            let function_ptr = function.as_ptr() as usize;
            while pos < bound {
                if instance.type_version() != version {
                    break;
                }
                let Some(still) =
                    resolve_type_method(instance, plan, object, method_name, method_attr_offset)
                else {
                    break;
                };
                if still.as_ptr() as usize != function_ptr {
                    break;
                }
                let Some(next_count) = count_value.checked_add(1) else {
                    break;
                };
                let arg = if let Some(tag) = crate::TaggedValue::try_small_int(count_value) {
                    tag.into_owned_ptr(instance)
                } else {
                    instance.new_int(count_value)
                };
                match crate::executor::call::try_simple_function_body(
                    instance,
                    function,
                    Some(object),
                    Some(arg),
                ) {
                    Some(Ok(value)) => {
                        unsafe { instance.release_object(value.as_ptr()) };
                        unsafe { instance.release_object(arg.as_ptr()) };
                    }
                    Some(Err(error)) => {
                        unsafe { instance.release_object(arg.as_ptr()) };
                        commit(pos, count_value, last_value)?;
                        return Err(error);
                    }
                    None => {
                        unsafe { instance.release_object(arg.as_ptr()) };
                        break;
                    }
                }
                last_value = Some(count_value);
                pos += 1;
                count_value = next_count;
                ran += 1;
            }
        }
        BlockBody::CallGlobalAdd1 { global_name_index } => {
            let Some(function) =
                global_value(instance, frame, code, plan, global_name_index as usize)
            else {
                return Ok(false);
            };
            let function_ptr = function.as_ptr() as usize;
            while pos < bound {
                let Some(current_fn) =
                    global_value(instance, frame, code, plan, global_name_index as usize)
                else {
                    break;
                };
                if current_fn.as_ptr() as usize != function_ptr {
                    break;
                }
                match crate::executor::call::try_simple_function_body(
                    instance, function, None, None,
                ) {
                    Some(Ok(value)) => unsafe { instance.release_object(value.as_ptr()) },
                    Some(Err(error)) => {
                        commit(pos, count_value, last_value)?;
                        return Err(error);
                    }
                    None => break,
                }
                let Some(next_count) = count_value.checked_add(1) else {
                    break;
                };
                last_value = Some(count_value);
                pos += 1;
                count_value = next_count;
                ran += 1;
            }
        }
        _ => return Ok(false),
    }

    if ran == 0 {
        return Ok(false);
    }
    commit(pos, count_value, last_value)?;
    decoder.set_position(offset);
    plan.hits.set(plan.hits.get().saturating_add(ran));
    Ok(true)
}

/// **W4b-5**：块内原生多迭代循环。
///
/// 只接受 `islice(count, 0, position, stop, 1)` 形状的 range 迭代器，且 body 已在
/// [`try_block`] 里验证过（无 trace/挂起/内存配额/异常表，属性/全局不变量成立）。
/// 每次分配前用 [`Instance::reserve_allocations`] 预约 GC 计数；预约失败就在**推进前**
/// 退出，让普通块路径在原来的分配点触发回收。循环期间没有 GC/用户代码 ⇒ 属性/全局
/// 不变量不会被终结器改写。
fn try_native_block(
    instance: &Instance,
    frame: &Frame,
    plan: &QuickPlan,
    block: &crate::code::QuickBlock,
    offset: usize,
    decoder: &mut crate::decode::Decoder,
    local_native: Option<(u32, i64, i64)>,
) -> Result<bool, ExecError> {
    // **W4b-5**：循环变量槽必须是普通局部；且上一轮旧值若是非 int，绑定第一轮时会释放它、
    // 可能跑 `__del__`（用户代码）⇒ 此时不能提升任何不变量，先退回普通块路径。
    // 释放待处理栈/延迟 GC 非空时，释放 int 也可能带出用户 `__del__`；不提升不变量。
    if instance.has_pending_releases() || instance.has_deferred_gc() {
        return Ok(false);
    }
    let int_type = instance.singletons().int_type();
    if unsafe { int_type.as_ref() }.slots.finalize.is_some() {
        return Ok(false);
    }
    if frame.slot_kind(block.store_slot as usize) != crate::code::SlotKind::Local {
        return Ok(false);
    }
    if let Some(previous) = frame.local_plain(block.store_slot as usize) {
        if instance.type_of(previous) != instance.singletons().int_type() {
            return Ok(false);
        }
    }
    if let Some((slot, _, _)) = local_native {
        if frame.slot_kind(slot as usize) != crate::code::SlotKind::Local {
            return Ok(false);
        }
    }
    let iterator = frame.peek_fast(instance);
    let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
    let crate::builtin_objects::ItStateKind::Islice {
        inner,
        start,
        position,
        stop,
        step,
    } = state.kind()
    else {
        return Ok(false);
    };
    // 只接 `range` 的最简单形状；start/step 不是 0/1 或上界为负都不跑原生。
    if start != 0 || step != 1 || stop < 0 {
        return Ok(false);
    }
    if !instance.hot_type_is(HotId::Count, instance.type_of(inner)) {
        return Ok(false);
    }
    let counter = unsafe { &*inner.as_ptr().cast::<crate::builtin_objects::CountIteratorObject>() };
    if counter.step() != 1 {
        return Ok(false);
    }
    let bound = start.max(stop);
    if position >= bound {
        return Ok(false);
    }
    let mut pos = position;
    let mut count_value = counter.current();
    let mut local_current = local_native.map(|(_, current, _)| current);
    let delta = local_native.map(|(_, _, delta)| delta);
    let local_slot = local_native.map(|(slot, _, _)| slot);
    // **W5-5**：循环变量延迟到退出时绑定。body 无调用/无 GC/无 trace ⇒ 循环内不可观察；
    // 每次迭代仍预约 item 的 GC 计数，退出时用预留分配造最后一个值。
    let mut last_value: Option<(i64, bool)> = None;
    let mut ran = 0u64;
    while pos < bound {
        if instance.interrupted() {
            bind_loop_last(instance, frame, block.store_slot, last_value)?;
            state.set_kind(crate::builtin_objects::ItStateKind::Islice {
                inner,
                start,
                position: pos,
                stop,
                step,
            });
            decoder.set_position(offset);
            return Err(ExecError::Interrupted);
        }
        let Some(next_count) = count_value.checked_add(1) else {
            break;
        };
        let item_value = count_value;
        let item_count = usize::from(!is_small_int(item_value));
        let mut new_local = None;
        let mut local_count = 0usize;
        if let (Some(slot), Some(current), Some(delta)) = (local_slot, local_current, delta) {
            let Some(value) = current.checked_add(delta) else {
                break;
            };
            local_count = usize::from(!is_small_int(value));
            new_local = Some((slot, value));
        }
        if !instance.reserve_allocations(item_count + local_count) {
            break;
        }
        // 预约已成功 ⇒ 下面全部分配走“不记账”版本，循环内不会触发 GC。
        pos += 1;
        count_value = next_count;
        // SAFETY: 刚验证 step==1 且未溢出。
        counter.bump().expect("刚校验过上界");
        last_value = Some((item_value, item_count == 1));
        if let Some((slot, value)) = new_local {
            if local_count == 1 {
                let pointer = frame.local_plain(slot as usize).expect("刚读过局部");
                let old = local_current.expect("有 local 就有旧值");
                if !(instance.int_in_place_ready(pointer, old, value)
                    && instance.mutate_int_in_place_reserved(pointer, old, value))
                {
                    let fresh = instance.new_int_reserved(value);
                    bind_local_owned(instance, frame, slot, fresh)?;
                }
            } else {
                let fresh = instance.new_int(value);
                bind_local_owned(instance, frame, slot, fresh)?;
            }
            local_current = Some(value);
        }
        ran += 1;
    }
    bind_loop_last(instance, frame, block.store_slot, last_value)?;
    state.set_kind(crate::builtin_objects::ItStateKind::Islice {
        inner,
        start,
        position: pos,
        stop,
        step,
    });
    decoder.set_position(offset);
    if ran > 0 {
        plan.hits.set(plan.hits.get() + ran);
    }
    Ok(ran > 0)
}

/// 绑定延迟的循环变量：`reserved` 表示该 item 的 GC 计数已在迭代中预约。
fn bind_loop_last(
    instance: &Instance,
    frame: &Frame,
    slot: u32,
    last: Option<(i64, bool)>,
) -> Result<(), ExecError> {
    let Some((value, reserved)) = last else {
        return Ok(());
    };
    let item = if reserved {
        instance.new_int_reserved(value)
    } else {
        instance.new_int(value)
    };
    bind_local(instance, frame, slot, item)
}

#[inline]
fn is_small_int(value: i64) -> bool {
    (crate::singleton::SMALL_INT_MIN..=crate::singleton::SMALL_INT_MAX).contains(&value)
}

/// 把 `value`（**新引用**）写进局部槽；旧值归调用方之外的所有权由本函数释放。
fn bind_local_owned(
    instance: &Instance,
    frame: &Frame,
    slot: u32,
    value: NonNull<Header>,
) -> Result<(), ExecError> {
    match frame.set_local(slot as usize, Some(value)) {
        Ok(previous) => {
            if let Some(previous) = previous {
                // SAFETY: 旧值由本帧交出。
                unsafe { instance.release_object(previous.as_ptr()) };
            }
            Ok(())
        }
        Err(error) => {
            // SAFETY: value 尚未交给帧。
            unsafe { instance.release_object(value.as_ptr()) };
            Err(ExecError::Frame(error))
        }
    }
}

/// 同 [`bind_local_owned`]，但用于循环变量（NEW 引用）。
fn bind_local(
    instance: &Instance,
    frame: &Frame,
    slot: u32,
    value: NonNull<Header>,
) -> Result<(), ExecError> {
    bind_local_owned(instance, frame, slot, value)
}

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
    let apply_add = |local: u32, amount: i64| -> Option<Added> {
        let pointer = frame.local_plain(local as usize)?;
        let current = is_exact_int(instance, pointer)?;
        let value = current.checked_add(amount)?;
        if instance.mutate_int_in_place(pointer, current, value) {
            Some(Added::InPlace(pointer))
        } else {
            Some(Added::New(instance.new_int(value)))
        }
    };
    let fused = plan.entries.get(offset).copied().flatten();
    match fused {
        Some(QuickFused::LoadAttrLocal { local, attr_index, attr_offset, next_offset }) => {
            let Some(object) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(name) = code.name_at(attr_index as usize) else { return Ok(false); };
            let Some(value) = fast_attr_read(instance, code, plan, object, name, attr_offset) else {
                return Ok(false);
            };
            crate::executor::runtime::push(instance, frame, value)?;
            plan.hits.set(plan.hits.get() + 1);
            decoder.set_position(next_offset);
            return Ok(true);
        }
        Some(QuickFused::StoreAttrLocalConst { local, amount, attr_index, attr_offset, next_offset }) => {
            let Some(object) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(name) = code.name_at(attr_index as usize) else { return Ok(false); };
            let value = instance.new_int(amount);
            if fast_attr_write(instance, code, plan, object, name, value, attr_offset) {
                plan.hits.set(plan.hits.get() + 1);
                decoder.set_position(next_offset);
                return Ok(true);
            }
            unsafe { instance.release_object(value.as_ptr()) };
            return Ok(false);
        }
        Some(QuickFused::AddConstLocal { local, amount, next_offset }) => {
            let Some(result) = apply_add(local, amount) else { return Ok(false); };
            finish_quick(instance, frame, plan, local, result, next_offset, decoder)
        }
        Some(QuickFused::LocalBinConst { local, amount, subtract, next_offset }) => {
            let Some(pointer) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(current) = is_exact_int(instance, pointer) else { return Ok(false); };
            let value = if subtract {
                current.checked_sub(amount)
            } else {
                current.checked_add(amount)
            };
            let Some(value) = value else { return Ok(false); };
            match crate::TaggedValue::try_small_int(value) {
                Some(tag) => frame.push_tagged(tag)?,
                None => frame.push(instance.new_int(value))?,
            }
            plan.hits.set(plan.hits.get() + 1);
            decoder.set_position(next_offset);
            Ok(true)
        }
        Some(QuickFused::CompareLocalConst { local, amount, cmp_index, next_offset }) => {
            let Some(pointer) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(left) = is_exact_int(instance, pointer) else { return Ok(false); };
            let Some(operator) = crate::opcode::get_cmp_op().get(cmp_index as usize).copied() else {
                return Ok(false);
            };
            let truth = match operator {
                "==" => left == amount,
                "!=" => left != amount,
                "<" => left < amount,
                "<=" => left <= amount,
                ">" => left > amount,
                ">=" => left >= amount,
                _ => return Ok(false),
            };
            frame.push_tagged(crate::TaggedValue::bool(truth))?;
            plan.hits.set(plan.hits.get() + 1);
            decoder.set_position(next_offset);
            Ok(true)
        }
        Some(QuickFused::CallGlobalLocalConst {
            global_index,
            local,
            amount,
            subtract,
            call_opcode,
            next_offset,
        }) => {
            let Some(pointer) = frame.local_plain(local as usize) else { return Ok(false); };
            let Some(current) = is_exact_int(instance, pointer) else { return Ok(false); };
            let value = if subtract {
                current.checked_sub(amount)
            } else {
                current.checked_add(amount)
            };
            let Some(value) = value else { return Ok(false); };
            let Some(callable) = global_load(instance, frame, code, plan, global_index as usize) else {
                return Ok(false);
            };
            // 调用期间全局名可能被改／删 ⇒ 先持一份引用（与被弹栈的实参一样是"新引用"）。
            unsafe { instance.incref_object(callable.as_ptr()) };
            let argument = instance.new_int(value);
            // **先推进解码位置**：被调方是脚本帧时这里返回 `DeferredScriptCall`，驱动压子帧后
            // 回到本帧续跑；位置必须已经指向 CALL 之后（与通用 `CALL` 指令同口径）。
            decoder.set_position(next_offset);
            let result = crate::executor::call::call_from_bytecode(
                instance,
                frame,
                callable,
                None,
                &[argument],
                Vec::new(),
                call_opcode,
            );
            unsafe { instance.release_object(callable.as_ptr()) };
            frame.push(result?)?;
            plan.hits.set(plan.hits.get() + 1);
            Ok(true)
        }
        Some(QuickFused::AddConstLocalFromStoreLoad { store_slot, local, amount, next_offset }) => {
            let Some(result) = apply_add(local, amount) else { return Ok(false); };
            if let Err(error) = store_loop_item(instance, frame, store_slot) {
                if let Added::New(pointer) = &result {
                    unsafe { instance.release_object(pointer.as_ptr()) };
                }
                return Err(error);
            }
            finish_quick(instance, frame, plan, local, result, next_offset, decoder)
        }
        Some(QuickFused::AddAttrLocal { store_slot, local, global_index, attr_index, attr_offset, next_offset }) => {
            let Some(object) = global_value(instance, frame, code, plan, global_index as usize) else { return Ok(false); };
            let Some(name) = code.name_at(attr_index as usize) else { return Ok(false); };
            let Some(value) = fast_attr_read(instance, code, plan, object, name, attr_offset) else { return Ok(false); };
            let Some(value) = is_exact_int(instance, value) else { return Ok(false); };
            let Some(result) = apply_add(local, value) else { return Ok(false); };
            if let Err(error) = store_loop_item(instance, frame, store_slot) {
                if let Added::New(pointer) = &result {
                    unsafe { instance.release_object(pointer.as_ptr()) };
                }
                return Err(error);
            }
            finish_quick(instance, frame, plan, local, result, next_offset, decoder)
        }
        Some(QuickFused::StoreAttrConst { store_slot, amount, global_index, attr_index, attr_offset, next_offset }) => {
            let Some(object) = global_value(instance, frame, code, plan, global_index as usize) else { return Ok(false); };
            let Some(name) = code.name_at(attr_index as usize) else { return Ok(false); };
            if let Some(ic) = plan.attr_slots.get(attr_offset).and_then(|slot| slot.get()) {
                if let Some(mapping) = crate::executor::protocol::instance_attributes(instance, object) {
                    if ic.kind == 2
                        && ic.type_address == instance.type_of(object).as_ptr() as usize
                        && ic.type_version == instance.type_version()
                        && ic.mapping_address == mapping.as_ptr() as usize
                    {
                        let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
                        if dict.version() == ic.keys_version {
                            if let Some((key, current)) = dict.entry(ic.position) {
                                if key.as_ptr() as usize == ic.key_address
                                    && current.as_ptr() as usize == ic.value_address
                                {
                                    store_loop_item(instance, frame, store_slot)?;
                                    plan.hits.set(plan.hits.get() + 1);
                                    decoder.set_position(next_offset);
                                    return Ok(true);
                                }
                            }
                        }
                    }
                }
            }
            let value = instance.new_int(amount);
            if !fast_attr_write(instance, code, plan, object, name, value, attr_offset) {
                unsafe { instance.release_object(value.as_ptr()) };
                return Ok(false);
            }
            store_loop_item(instance, frame, store_slot)?;
            plan.hits.set(plan.hits.get() + 1);
            decoder.set_position(next_offset);
            Ok(true)
        }
        Some(QuickFused::AddLenList { store_slot, local, global_index, next_offset }) => {
            let Some(len_fn) = global_value(instance, frame, code, plan, global_index as usize) else { return Ok(false); };
            if unsafe { len_fn.as_ref() }.ty() != instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin") {
                return Ok(false);
            }
            // SAFETY: 类型刚确认。
            if unsafe { &*len_fn.as_ptr().cast::<crate::BuiltinFunctionObject>() }.name() != "len" {
                return Ok(false);
            }
            let Some(result) = apply_add(local, 1) else { return Ok(false); };
            if let Err(error) = store_loop_item(instance, frame, store_slot) {
                if let Added::New(pointer) = &result {
                    unsafe { instance.release_object(pointer.as_ptr()) };
                }
                return Err(error);
            }
            finish_quick(instance, frame, plan, local, result, next_offset, decoder)
        }
        Some(QuickFused::CallMethodAttrGet {
            local,
            method_name_index,
            method_attr_offset,
            next_offset,
            discard,
        }) => {
            let Some(object) = frame.local_plain(local as usize) else {
                return Ok(false);
            };
            let Some(method_name) = code.name_at(method_name_index as usize) else {
                return Ok(false);
            };
            let Some(function) =
                resolve_type_method(instance, plan, object, method_name, method_attr_offset)
            else {
                return Ok(false);
            };
            match crate::executor::call::try_simple_function_body(
                instance,
                function,
                Some(object),
                None,
            ) {
                Some(Ok(value)) => {
                    if discard {
                        unsafe { instance.release_object(value.as_ptr()) };
                    } else {
                        crate::executor::runtime::push_owned(instance, frame, value)?;
                    }
                    plan.hits.set(plan.hits.get() + 1);
                    decoder.set_position(next_offset);
                    Ok(true)
                }
                Some(Err(error)) => Err(error),
                None => Ok(false),
            }
        }
        Some(QuickFused::CallMethodAttrSet {
            local,
            arg_local,
            method_name_index,
            method_attr_offset,
            next_offset,
            discard,
        }) => {
            let Some(object) = frame.local_plain(local as usize) else {
                return Ok(false);
            };
            let Some(arg) = frame.local_plain(arg_local as usize) else {
                return Ok(false);
            };
            let Some(method_name) = code.name_at(method_name_index as usize) else {
                return Ok(false);
            };
            let Some(function) =
                resolve_type_method(instance, plan, object, method_name, method_attr_offset)
            else {
                return Ok(false);
            };
            match crate::executor::call::try_simple_function_body(
                instance,
                function,
                Some(object),
                Some(arg),
            ) {
                Some(Ok(value)) => {
                    if discard {
                        unsafe { instance.release_object(value.as_ptr()) };
                    } else {
                        crate::executor::runtime::push_owned(instance, frame, value)?;
                    }
                    plan.hits.set(plan.hits.get() + 1);
                    decoder.set_position(next_offset);
                    Ok(true)
                }
                Some(Err(error)) => Err(error),
                None => Ok(false),
            }
        }
        Some(QuickFused::CallGlobalAdd1 {
            global_name_index,
            next_offset,
            discard,
        }) => {
            let Some(function) =
                global_value(instance, frame, code, plan, global_name_index as usize)
            else {
                return Ok(false);
            };
            match crate::executor::call::try_simple_function_body(instance, function, None, None) {
                Some(Ok(value)) => {
                    if discard {
                        unsafe { instance.release_object(value.as_ptr()) };
                    } else {
                        crate::executor::runtime::push_owned(instance, frame, value)?;
                    }
                    plan.hits.set(plan.hits.get() + 1);
                    decoder.set_position(next_offset);
                    Ok(true)
                }
                Some(Err(error)) => Err(error),
                None => Ok(false),
            }
        }
        None => Ok(false),
    }
}

/// B：解析类型上的脚本方法（优先 method IC kind=5），并在命中时回填 IC。
fn resolve_type_method(
    instance: &Instance,
    plan: &QuickPlan,
    object: NonNull<Header>,
    method_name: &str,
    method_attr_offset: usize,
) -> Option<NonNull<Header>> {
    let object_type = instance.type_of(object);
    let type_address = object_type.as_ptr() as usize;
    let version = instance.type_version();
    if let Some(ic) = plan.attr_slots.get(method_attr_offset).and_then(|slot| slot.get()) {
        if ic.kind == 5
            && ic.type_address == type_address
            && ic.type_version == version
        {
            return NonNull::new(ic.value_address as *mut Header);
        }
    }
    let (owner, entry) = instance.type_lookup_owner(object_type, method_name)?;
    let _ = owner;
    let fn_type = instance.type_of(entry);
    if fn_type != instance.hot_type(HotId::Function).expect("function") {
        return None;
    }
    if let Some(slot) = plan.attr_slots.get(method_attr_offset) {
        slot.set(Some(crate::code::AttrInline {
            kind: 5,
            type_address,
            type_version: version,
            mapping_address: 0,
            keys_version: 0,
            position: 0,
            key_address: 0,
            value_address: entry.as_ptr() as usize,
        }));
    }
    Some(entry)
}

fn store_loop_item(
    instance: &Instance,
    frame: &Frame,
    store_slot: u32,
) -> Result<(), ExecError> {
    let item = frame.pop_fast(instance);
    match frame.set_local(store_slot as usize, Some(item)) {
        Ok(previous) => {
            if let Some(previous) = previous {
                unsafe { instance.release_object(previous.as_ptr()) };
            }
            Ok(())
        }
        Err(error) => {
            unsafe { instance.release_object(item.as_ptr()) };
            Err(ExecError::Frame(error))
        }
    }
}

fn finish_quick(
    instance: &Instance,
    frame: &Frame,
    plan: &crate::code::QuickPlan,
    local: u32,
    result: Added,
    next_offset: usize,
    decoder: &mut crate::decode::Decoder,
) -> Result<bool, ExecError> {
    match result {
        Added::New(result) => match frame.set_local(local as usize, Some(result)) {
            Ok(previous) => {
                if let Some(previous) = previous {
                    unsafe { instance.release_object(previous.as_ptr()) };
                }
            }
            Err(error) => {
                unsafe { instance.release_object(result.as_ptr()) };
                return Err(ExecError::Frame(error));
            }
        },
        Added::InPlace(pointer) => {
            if let Err(error) = frame.replace_local_same(local as usize, pointer) {
                return Err(ExecError::Frame(error));
            }
        }
    }
    plan.hits.set(plan.hits.get() + 1);
    decoder.set_position(next_offset);
    Ok(true)
}




fn global_value(
    instance: &Instance,
    frame: &Frame,
    code: &CodeObject,
    plan: &QuickPlan,
    index: usize,
) -> Option<NonNull<Header>> {
    let name = code.name_at(index)?;
    let globals = frame.effective_globals()?;
    // 只有**精确 dict** 才能安全按 DictObject 读位置；子类/自定义映射走旧路径。
    if instance.hot_type_is(HotId::Dict, instance.type_of(globals)) {
        let globals_dict = unsafe { &*globals.as_ptr().cast::<crate::DictObject>() };
        if let Some(ic) = plan.global_slots.get(index).and_then(|slot| slot.get()) {
            if ic.globals_address == globals.as_ptr() as usize
                && ic.globals_version == globals_dict.version()
            {
                let mapping = if ic.mapping_address == globals.as_ptr() as usize {
                    Some(globals)
                } else {
                    instance
                        .builtins()
                        .filter(|builtins| builtins.as_ptr() as usize == ic.mapping_address)
                };
                if let Some(mapping) = mapping {
                    let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
                    if dict.version() == ic.keys_version {
                        if let Some((key, value)) = dict.entry(ic.position) {
                            if key.as_ptr() as usize == ic.key_address {
                                return Some(value);
                            }
                        }
                    }
                }
            }
        }
        if let Some(value) = instance.dict_get(globals, name) {
            cache_global(instance, plan, index, globals, globals_dict, globals, name);
            return Some(value);
        }
        if let Some(builtins) = instance.builtins() {
            if instance.hot_type_is(HotId::Dict, instance.type_of(builtins)) {
                if let Some(value) = instance.dict_get(builtins, name) {
                    cache_global(instance, plan, index, globals, globals_dict, builtins, name);
                    return Some(value);
                }
            }
        }
        return None;
    }
    if let Some(value) = instance.dict_get(globals, name) {
        return Some(value);
    }
    instance.builtins().and_then(|builtins| instance.dict_get(builtins, name))
}

/// 记一次全局加载的 CodeObject 级位置缓存（`globals` 是当前全局 dict）。
fn cache_global(
    instance: &Instance,
    plan: &QuickPlan,
    index: usize,
    globals: NonNull<Header>,
    globals_dict: &crate::DictObject,
    mapping: NonNull<Header>,
    name: &str,
) {
    let Some(position) = instance.dict_position_by_name_public(mapping, name) else {
        return;
    };
    let dict = unsafe { &*mapping.as_ptr().cast::<crate::DictObject>() };
    let Some((key, _)) = dict.entry(position) else { return; };
    if let Some(slot) = plan.global_slots.get(index) {
        slot.set(Some(crate::code::GlobalInline {
            globals_address: globals.as_ptr() as usize,
            globals_version: globals_dict.version(),
            mapping_address: mapping.as_ptr() as usize,
            keys_version: dict.version(),
            position,
            key_address: key.as_ptr() as usize,
        }));
    }
}

/// **W4b-2c**：普通 `LOAD_GLOBAL` 的全局位置缓存入口（未命中返回 `None`）。
pub(crate) fn global_load(
    instance: &Instance,
    frame: &Frame,
    code: &CodeObject,
    plan: &QuickPlan,
    index: usize,
) -> Option<NonNull<Header>> {
    // **非精确 dict 的全局映射**可能定义 `__missing__`：这里提前返回 builtins 会绕过它
    // ⇒ 直接交回 `step_names` 的原路径（那里先问 `__missing__` 再问 builtins）。
    let globals = frame.effective_globals()?;
    if !instance.hot_type_is(HotId::Dict, instance.type_of(globals)) {
        return None;
    }
    global_value(instance, frame, code, plan, index)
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
