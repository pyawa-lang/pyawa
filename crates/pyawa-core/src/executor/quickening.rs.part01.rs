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

