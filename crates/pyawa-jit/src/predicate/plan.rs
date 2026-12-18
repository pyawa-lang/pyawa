// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use std::collections::HashMap;
use pyawa_core::decode::{Decoder, Instruction};
use pyawa_core::opcode::{get_cmp_op, get_nb_ops, opname};
use pyawa_core::{CodeObject, Instance};

use super::types::*;
/// **编译期形状判定**（`DESIGN-JIT` §7「编译期拒绝」）。
///
/// 通过即返回解码好的 [`Plan`]；不通过返回**固定**的拒绝原因（台账只记一次）。
/// 这里只读 `CodeObject` 与 `Instance` 的公开面（`OM-6`）。
pub fn compile_plan(instance: &Instance, code: &CodeObject) -> Result<Plan, BlockReason> {
    // v1 不支持 cell 槽：`LOAD_FAST` 的槽号与 `cells` 下标是两套编号（`Frame::local` 会转），
    // 生成代码里不接这套映射。
    if !code.cellvars().is_empty() || !code.freevars().is_empty() {
        return Err(BlockReason::Cells);
    }
    // `BC-33`：两字节一码元。
    let code_units = code.code().len() / 2;
    if code_units > MAX_CODE_UNITS {
        return Err(BlockReason::TooLarge);
    }
    let instructions = decode_all(code).ok_or(BlockReason::Malformed)?;
    let nlocals = code.nlocals();
    let rewritten = crate::range::rewrite(code, &instructions);
    let (instructions, range_guards) = match rewritten? {
        Some((rewritten, guards)) => (rewritten, guards),
        None => (instructions, Vec::new()),
    };
    let rewritten = crate::for_each::rewrite(code, &instructions, nlocals);
    let (instructions, extra_locals, initialized_locals, iter_subscripts) = match rewritten? {
        Some((rewritten, extra, initialized, subscripts)) => {
            (rewritten, extra, initialized, subscripts)
        }
        None => (instructions, 0, Vec::new(), Vec::new()),
    };
    let instructions = match crate::tail_call::rewrite(&instructions) {
        Some(rewritten) => rewritten,
        None => instructions,
    };
    let mut range_guards = range_guards;
    if !has_back_edge(&instructions)
        && !has_tail_call(&instructions)
        && !instructions.iter().any(|instruction| {
            matches!(opname(u16::from(instruction.opcode)), Some("CALL" | "CALL_KW"))
        })
    {
        return Err(BlockReason::NoBackEdge);
    }
    let local_limit = nlocals + extra_locals;
    let boundaries: Vec<usize> = instructions.iter().map(|item| item.offset).collect();
    let intrinsics = intrinsic_calls(code, &instructions);
    let mut builtin_callables = Vec::new();
    for instruction in &instructions {
        if opname(u16::from(instruction.opcode)) == Some("LOAD_GLOBAL")
            && instruction.oparg & 1 != 0
            && !intrinsics.contains_key(&instruction.offset)
        {
            let name_index = (instruction.oparg >> 1) as usize;
            if builtin_callables.iter().any(|(index, _)| *index == name_index) {
                continue;
            }
            let Some(name) = code.name_at(name_index) else {
                continue;
            };
            let expected = instance
                .builtins()
                .and_then(|builtins| instance.dict_get(builtins, name));
            if let Some(expected) = expected {
                builtin_callables.push((name_index, expected.as_ptr() as usize));
            }
        }
    }
    let mut object_globals = Vec::new();
    for instruction in &instructions {
        if opname(u16::from(instruction.opcode)) == Some("LOAD_GLOBAL")
            && instruction.oparg & 1 != 0
            && !intrinsics.contains_key(&instruction.offset)
        {
            let name_index = (instruction.oparg >> 1) as usize;
            if builtin_callables
                .iter()
                .any(|(index, _)| *index == name_index)
                || object_globals.contains(&name_index)
            {
                continue;
            }
            object_globals.push(name_index);
        }
    }

    let mut method_calls = Vec::new();
    for index in 0..instructions.len().saturating_sub(1) {
        let load = instructions[index];
        if opname(u16::from(load.opcode)) != Some("LOAD_ATTR") || load.oparg & 1 == 0 {
            continue;
        }
        let name_index = (load.oparg >> 1) as usize;
        let id = match code.name_at(name_index) {
            Some("bit_length") => 14u8,
            Some("bit_count") => 15,
            Some(_) | None => continue,
        };
        let call = instructions[index + 1];
        if opname(u16::from(call.opcode)) == Some("CALL") && call.oparg == 0 {
            method_calls.push((load.offset, call.offset, id));
        }
    }
    let method_at = |offset: usize| {
        method_calls
            .iter()
            .find(|(load, call, _)| *load == offset || *call == offset)
            .map(|(_, _, id)| *id)
    };
    let tail_or_discard = |call_index: usize| -> Option<()> {
        let next = instructions.get(call_index + 1)?;
        let next_name = opname(u16::from(next.opcode));
        if next_name == Some("RETURN_VALUE") {
            return (call_index + 2 == instructions.len()).then_some(());
        }
        if next_name == Some("POP_TOP") {
            let load = instructions.get(call_index + 2)?;
            let ret = instructions.get(call_index + 3)?;
            let load_name = opname(u16::from(load.opcode));
            let load_ok = load_name == Some("LOAD_SMALL_INT")
                || matches!(load_name, Some("LOAD_FAST" | "LOAD_FAST_BORROW"));
            return (load_ok
                && opname(u16::from(ret.opcode)) == Some("RETURN_VALUE")
                && call_index + 4 == instructions.len())
            .then_some(());
        }
        None
    };
    let mut general_method_calls = Vec::new();
    for index in 0..instructions.len().saturating_sub(1) {
        let load = instructions[index];
        if opname(u16::from(load.opcode)) != Some("LOAD_ATTR") || load.oparg & 1 == 0 {
            continue;
        }
        let name_index = (load.oparg >> 1) as usize;
        if matches!(code.name_at(name_index), Some("bit_length" | "bit_count")) {
            continue;
        }
        let mut call_index = index + 1;
        while call_index < instructions.len()
            && opname(u16::from(instructions[call_index].opcode)) != Some("CALL")
        {
            call_index += 1;
        }
        if call_index >= instructions.len() {
            continue;
        }
        let call = instructions[call_index];
        if tail_or_discard(call_index).is_some() {
            general_method_calls.push((
                load.offset,
                call.offset,
                name_index,
                call.oparg as usize,
            ));
        }
    }
    let general_at = |offset: usize| {
        general_method_calls
            .iter()
            .find(|(load, call, _, _)| *load == offset || *call == offset)
            .copied()
    };

    let mut object_add_tails = Vec::new();
    let add_tail = |instruction: Instruction| {
        opname(u16::from(instruction.opcode)) == Some("BINARY_OP")
            && get_nb_ops()
                .get(instruction.oparg as usize)
                .is_some_and(|(name, _)| *name == "NB_ADD")
    };
    if instructions.len() >= 2 {
        let last = instructions[instructions.len() - 1];
        let add = instructions[instructions.len() - 2];
        if opname(u16::from(last.opcode)) == Some("RETURN_VALUE") && add_tail(add) {
            object_add_tails.push(add.offset);
        }
    }
    if instructions.len() >= 4 {
        let add = instructions[instructions.len() - 4];
        let store = instructions[instructions.len() - 3];
        let load = instructions[instructions.len() - 2];
        let ret = instructions[instructions.len() - 1];
        let same_slot = opname(u16::from(store.opcode)) == Some("STORE_FAST")
            && matches!(
                opname(u16::from(load.opcode)),
                Some("LOAD_FAST" | "LOAD_FAST_BORROW")
            )
            && store.oparg == load.oparg;
        if add_tail(add)
            && same_slot
            && opname(u16::from(ret.opcode)) == Some("RETURN_VALUE")
        {
            object_add_tails.push(add.offset);
        }
    }

    let mut object_mul_tails = Vec::new();
    let mul_tail = |mul: Instruction| {
        opname(u16::from(mul.opcode)) == Some("BINARY_OP")
            && get_nb_ops()
                .get(mul.oparg as usize)
                .is_some_and(|(name, _)| *name == "NB_MULTIPLY")
    };
    if instructions.len() >= 2 {
        let last = instructions[instructions.len() - 1];
        let mul = instructions[instructions.len() - 2];
        if opname(u16::from(last.opcode)) == Some("RETURN_VALUE") && mul_tail(mul) {
            object_mul_tails.push(mul.offset);
        }
    }
    if instructions.len() >= 4 {
        let mul = instructions[instructions.len() - 4];
        let store = instructions[instructions.len() - 3];
        let load = instructions[instructions.len() - 2];
        let ret = instructions[instructions.len() - 1];
        let same_slot = opname(u16::from(store.opcode)) == Some("STORE_FAST")
            && matches!(
                opname(u16::from(load.opcode)),
                Some("LOAD_FAST" | "LOAD_FAST_BORROW")
            )
            && store.oparg == load.oparg;
        if mul_tail(mul)
            && same_slot
            && opname(u16::from(ret.opcode)) == Some("RETURN_VALUE")
        {
            object_mul_tails.push(mul.offset);
        }
    }

    let mut add_len_tails = Vec::new();
    let mut add_len_guard = None;
    let add_len_add = |add: Instruction| {
        opname(u16::from(add.opcode)) == Some("BINARY_OP")
            && get_nb_ops()
                .get(add.oparg as usize)
                .is_some_and(|(name, _)| *name == "NB_ADD")
    };
    let add_len_tail = |call: Instruction, ret: Instruction| {
        opname(u16::from(call.opcode)) == Some("CALL")
            && call.oparg == 1
            && opname(u16::from(ret.opcode)) == Some("RETURN_VALUE")
    };
    // `LOAD_GLOBAL len|NULL; a; b; +; CALL 1; RETURN`（两条 load）
    if instructions.len() >= 6 {
        let load = instructions[instructions.len() - 6];
        let add = instructions[instructions.len() - 3];
        let call = instructions[instructions.len() - 2];
        let ret = instructions[instructions.len() - 1];
        if opname(u16::from(load.opcode)) == Some("LOAD_GLOBAL")
            && load.oparg & 1 != 0
            && code.name_at((load.oparg >> 1) as usize) == Some("len")
            && add_len_add(add)
            && add_len_tail(call, ret)
        {
            add_len_tails.push(add.offset);
            add_len_guard = Some((load.oparg >> 1) as usize);
        }
    }
    // `LOAD_GLOBAL len|NULL; <两槽 load>; +; CALL 1; RETURN`（合形 load）
    if instructions.len() >= 5 {
        let load = instructions[instructions.len() - 5];
        let add = instructions[instructions.len() - 3];
        let call = instructions[instructions.len() - 2];
        let ret = instructions[instructions.len() - 1];
        if opname(u16::from(load.opcode)) == Some("LOAD_GLOBAL")
            && load.oparg & 1 != 0
            && code.name_at((load.oparg >> 1) as usize) == Some("len")
            && add_len_add(add)
            && add_len_tail(call, ret)
        {
            add_len_tails.push(add.offset);
            add_len_guard = Some((load.oparg >> 1) as usize);
        }
    }
    if let Some(name) = add_len_guard {
        if !range_guards.contains(&name) {
            range_guards.push(name);
        }
    }

    let mut mul_len_tails = Vec::new();
    let mul_len_add = |mul: Instruction| {
        opname(u16::from(mul.opcode)) == Some("BINARY_OP")
            && get_nb_ops()
                .get(mul.oparg as usize)
                .is_some_and(|(name, _)| *name == "NB_MULTIPLY")
    };
    for distance in [5usize, 6] {
        if instructions.len() >= distance {
            let load = instructions[instructions.len() - distance];
            let mul = instructions[instructions.len() - 3];
            let call = instructions[instructions.len() - 2];
            let ret = instructions[instructions.len() - 1];
            if opname(u16::from(load.opcode)) == Some("LOAD_GLOBAL")
                && load.oparg & 1 != 0
                && code.name_at((load.oparg >> 1) as usize) == Some("len")
                && mul_len_add(mul)
                && opname(u16::from(call.opcode)) == Some("CALL")
                && call.oparg == 1
                && opname(u16::from(ret.opcode)) == Some("RETURN_VALUE")
            {
                mul_len_tails.push(mul.offset);
                let name = (load.oparg >> 1) as usize;
                if !range_guards.contains(&name) {
                    range_guards.push(name);
                }
                break;
            }
        }
    }

    let mut method_len_tails = Vec::new();
    if instructions.len() >= 6 {
        let load_len = instructions[instructions.len() - 6];
        let load_obj = instructions[instructions.len() - 5];
        let load_attr = instructions[instructions.len() - 4];
        let call_method = instructions[instructions.len() - 3];
        let call_len = instructions[instructions.len() - 2];
        let ret = instructions[instructions.len() - 1];
        if opname(u16::from(load_len.opcode)) == Some("LOAD_GLOBAL")
            && load_len.oparg & 1 != 0
            && code.name_at((load_len.oparg >> 1) as usize) == Some("len")
            && matches!(
                opname(u16::from(load_obj.opcode)),
                Some("LOAD_FAST" | "LOAD_FAST_BORROW")
            )
            && opname(u16::from(load_attr.opcode)) == Some("LOAD_ATTR")
            && load_attr.oparg & 1 != 0
            && opname(u16::from(call_method.opcode)) == Some("CALL")
            && call_method.oparg == 0
            && opname(u16::from(call_len.opcode)) == Some("CALL")
            && call_len.oparg == 1
            && opname(u16::from(ret.opcode)) == Some("RETURN_VALUE")
        {
            let name = (load_attr.oparg >> 1) as usize;
            method_len_tails.push((load_attr.offset, call_method.offset, call_len.offset, name));
            let len_name = (load_len.oparg >> 1) as usize;
            if !range_guards.contains(&len_name) {
                range_guards.push(len_name);
            }
        }
    }

    // **纯帧非尾 CALL**：只在无副作用帧里放行（先 native）。
    // 纯帧 = 没有对象写/读属性/下标/方法/内建调用/循环迭代；只允许普通 CALL，
    // 且 CALL 的 callee 在运行时必须仍是当前函数（helper 检查），结果只能是 int/bool。
    let mut pure_frame = !instructions.iter().any(|instruction| {
        let Some(name) = opname(u16::from(instruction.opcode)) else {
            return true;
        };
        matches!(
            name,
            "STORE_ATTR"
                | "LOAD_ATTR"
                | "STORE_SUBSCR"
                | "BINARY_SUBSCR"
                | "PUSH_NULL"
                | "BUILD_LIST"
                | "BUILD_TUPLE"
                | "BUILD_MAP"
                | "BUILD_SET"
                | "FOR_ITER"
                | "GET_ITER"
                | "END_FOR"
                | "POP_ITER"
                | "RAISE_VARARGS"
                | "SEND"
                | "YIELD_VALUE"
                | "YIELD_FROM"
        )
    });
    let mut value_calls = Vec::new();
    if pure_frame {
        for instruction in &instructions {
            if opname(u16::from(instruction.opcode)) != Some("CALL")
                || instruction.oparg as usize > crate::call::CALL_SCRATCH
            {
                continue;
            }
            if method_at(instruction.offset).is_some()
                || general_at(instruction.offset).is_some()
                || intrinsics.contains_key(&instruction.offset)
                || method_len_tails.iter().any(|(_, call_method, call_len, _)| {
                    *call_method == instruction.offset || *call_len == instruction.offset
                })
                || tail_or_discard(
                    instructions
                        .iter()
                        .position(|candidate| candidate.offset == instruction.offset)
                        .unwrap_or(usize::MAX),
                )
                .is_some()
            {
                // 纯帧只允许“结果回 JIT 值栈”的 CALL；任何其它调用都可能有副作用。
                pure_frame = false;
                break;
            }
            // 其余 CALL（非尾/非丢弃、非纯内建）就是值调用候选。
            value_calls.push(instruction.offset);
        }
    }
    if !pure_frame {
        value_calls.clear();
    }

    let mut constants: HashMap<usize, i64> = HashMap::new();
    let mut saw_return = false;
    for (index, instruction) in instructions.iter().enumerate() {
        let name = opname(u16::from(instruction.opcode)).ok_or(BlockReason::Malformed)?;
        if !is_supported(name) {
            return Err(BlockReason::UnsupportedInstruction);
        }
        // `BC-55`：跳转目标必须是**指令边界**（解出来的偏移集合），且落在这段码元内。
        if let Some(target) = instruction.jump_target() {
            if boundaries.binary_search(&target).is_err() {
                return Err(BlockReason::Malformed);
            }
        }
        match name {
            "LOAD_FAST" | "LOAD_FAST_BORROW" | "STORE_FAST" => {
                if instruction.oparg as usize >= local_limit {
                    return Err(BlockReason::Malformed);
                }
            }
            "LOAD_FAST_LOAD_FAST" | "LOAD_FAST_BORROW_LOAD_FAST_BORROW" => {
                let high = (instruction.oparg >> 4) as usize;
                let low = (instruction.oparg & 0x0F) as usize;
                if high >= local_limit || low >= local_limit {
                    return Err(BlockReason::Malformed);
                }
            }
            "STORE_FAST_LOAD_FAST" => {
                let store = (instruction.oparg >> 4) as usize;
                let load = (instruction.oparg & 0x0F) as usize;
                if store >= local_limit || load >= local_limit {
                    return Err(BlockReason::Malformed);
                }
            }
            "STORE_FAST_STORE_FAST" => {
                let high = (instruction.oparg >> 4) as usize;
                let low = (instruction.oparg & 0x0F) as usize;
                if high >= local_limit || low >= local_limit {
                    return Err(BlockReason::Malformed);
                }
            }
            "LOAD_GLOBAL" => {
                if (instruction.oparg >> 1) as usize >= code.name_count() {
                    return Err(BlockReason::Malformed);
                }
                // 低位 1 = 调用前压 NULL：纯内建由 intrinsic_calls 认，其它只接可调用内建
                // （print 等，入口守卫同一对象）。
                if instruction.oparg & 1 != 0
                    && !intrinsics.contains_key(&instruction.offset)
                    && !builtin_callables
                        .iter()
                        .any(|(name_index, _)| *name_index == (instruction.oparg >> 1) as usize)
                    && !object_globals.contains(&((instruction.oparg >> 1) as usize))
                {
                    return Err(BlockReason::UnsupportedInstruction);
                }
            }
            "LOAD_ATTR" => {
                // 低位是方法形态：只接精确 int 的 bit_length/bit_count（Plan 已配好 CALL）。
                if instruction.oparg & 1 != 0
                    && method_at(instruction.offset).is_none()
                    && general_at(instruction.offset).is_none()
                    && !method_len_tails
                        .iter()
                        .any(|(load, _, _, _)| *load == instruction.offset)
                {
                    return Err(BlockReason::UnsupportedInstruction);
                }
                if (instruction.oparg >> 1) as usize >= code.name_count() {
                    return Err(BlockReason::Malformed);
                }
            }
            "STORE_ATTR" => {
                if instruction.oparg as usize >= code.name_count() {
                    return Err(BlockReason::Malformed);
                }
            }
            "CALL" => {
                if instruction.oparg as usize > crate::call::CALL_SCRATCH {
                    return Err(BlockReason::UnsupportedInstruction);
                }
                if method_len_tails.iter().any(|(_, call_method, call_len, _)| {
                    *call_method == instruction.offset || *call_len == instruction.offset
                }) {
                    continue;
                }
                if method_at(instruction.offset).is_some() {
                    if instruction.oparg != 0 {
                        return Err(BlockReason::UnsupportedInstruction);
                    }
                    continue;
                }
                if let Some((_, _, _, nargs)) = general_at(instruction.offset) {
                    if instruction.oparg as usize != nargs {
                        return Err(BlockReason::UnsupportedInstruction);
                    }
                    continue;
                }
                // 纯内建 len/abs：任意位置（结果 int，无副作用）。
                if let Some(id) = intrinsics.get(&instruction.offset) {
                    if instruction.oparg as usize != intrinsic_arity(*id) {
                        return Err(BlockReason::UnsupportedInstruction);
                    }
                } else {
                    // 其余只接两种收尾：
                    // ① 尾调用：`CALL; RETURN_VALUE`（最后两条）；
                    // ② 丢弃结果：`CALL; POP_TOP; LOAD_SMALL_INT; RETURN_VALUE`（最后四条），
                    //    结果由 helper 丢弃，调用后只剩常量返回，不再可能回落。
                    let next = instructions.get(index + 1).ok_or(BlockReason::Malformed)?;
                    let next_name = opname(u16::from(next.opcode));
                    if next_name == Some("RETURN_VALUE") {
                        if index + 2 != instructions.len() {
                            return Err(BlockReason::UnsupportedInstruction);
                        }
                    } else if next_name == Some("POP_TOP") {
                        let load = instructions.get(index + 2).ok_or(BlockReason::Malformed)?;
                        let ret = instructions.get(index + 3).ok_or(BlockReason::Malformed)?;
                        let load_name = opname(u16::from(load.opcode));
                        let load_ok = load_name == Some("LOAD_SMALL_INT")
                            || matches!(load_name, Some("LOAD_FAST" | "LOAD_FAST_BORROW"));
                        if !load_ok
                            || opname(u16::from(ret.opcode)) != Some("RETURN_VALUE")
                            || index + 4 != instructions.len()
                        {
                            return Err(BlockReason::UnsupportedInstruction);
                        }
                    } else if value_calls.contains(&instruction.offset) {
                        // 纯帧非尾 CALL：结果由值调用 helper 压回 JIT 值栈。
                    } else {
                        return Err(BlockReason::UnsupportedInstruction);
                    }
                }
            }
            "LOAD_CONST" => {
                let index = instruction.oparg as usize;
                let raw = code.constant(index).ok_or(BlockReason::NonIntegerConst)?;
                if instance.type_of(raw) != instance.singletons().int_type() {
                    return Err(BlockReason::NonIntegerConst);
                }
                let value = instance.int_value(raw).ok_or(BlockReason::NonIntegerConst)?;
                constants.insert(index, value);
            }
            "BINARY_OP" => {
                let index = instruction.oparg as usize;
                let Some((name, _)) = get_nb_ops().get(index) else {
                    return Err(BlockReason::Malformed);
                };
                if !is_supported_binary(name) {
                    return Err(BlockReason::UnsupportedInstruction);
                }
            }
            "COMPARE_OP" => {
                if (instruction.oparg >> 5) as usize >= get_cmp_op().len() {
                    return Err(BlockReason::Malformed);
                }
            }
            "RETURN_VALUE" => saw_return = true,
            _ => {}
        }
    }
    if !saw_return {
        return Err(BlockReason::Malformed);
    }
    let tail_only = has_tail_call(&instructions) && value_calls.is_empty();
    Ok(Plan {
        instructions,
        constants,
        nlocals,
        stacksize: code.stacksize(),
        range_guards,
        extra_locals,
        initialized_locals,
        builtin_callables,
        object_globals,
        iter_subscripts,
        method_calls,
        general_method_calls,
        object_add_tails,
        object_mul_tails,
        add_len_tails,
        mul_len_tails,
        method_len_tails,
        writeback_locals: false,
        value_calls,
        tail_only,
    })
}

/// 解出全部指令；任何解码错误都当形状不合法（不猜）。
pub(crate) fn decode_all(code: &CodeObject) -> Option<Vec<Instruction>> {
    let mut decoder = Decoder::new(code.code());
    let mut instructions = Vec::new();
    loop {
        match decoder.next_instruction() {
            Ok(Some(instruction)) => instructions.push(instruction),
            Ok(None) => break,
            Err(_) => return None,
        }
    }
    if instructions.is_empty() {
        return None;
    }
    Some(instructions)
}

/// 无回边帧也可以编译的唯一形态：至少有一条尾调用/丢弃调用。
///
/// 这不承诺 TCO；递归深度、traceback、RecursionError 都由现有调用桥保持原样。
fn has_tail_call(instructions: &[Instruction]) -> bool {
    instructions.iter().enumerate().any(|(index, instruction)| {
        let Some(name) = opname(u16::from(instruction.opcode)) else {
            return false;
        };
        if name != "CALL" && name != "CALL_KW" {
            return false;
        }
        match instructions.get(index + 1).and_then(|next| {
            opname(u16::from(next.opcode))
        }) {
            Some("RETURN_VALUE") => true,
            Some("POP_TOP") => matches!(
                instructions.get(index + 2).and_then(|next| opname(u16::from(next.opcode))),
                Some("RETURN_VALUE")
            ),
            _ => false,
        }
    })
}

/// 该 code 是否含 CALL/CALL_KW（递归/调用形状；无回边时用于递归 opt-in 判断）。
pub fn has_call_code(code: &CodeObject) -> bool {
    decode_all(code).is_some_and(|instructions| {
        instructions.iter().any(|instruction| {
            matches!(opname(u16::from(instruction.opcode)), Some("CALL" | "CALL_KW"))
        })
    })
}

/// 给入口做“无回边函数热度门”用：只读 code，解码一次。
pub fn has_back_edge_code(code: &CodeObject) -> bool {
    decode_all(code).is_some_and(|instructions| has_back_edge(&instructions))
}

/// 含后向跳转（`BC-55` 的口径：`JUMP_BACKWARD*` 且目标在自身之前）＝ 有循环。
fn has_back_edge(instructions: &[Instruction]) -> bool {
    instructions.iter().any(|instruction| {
        let Some(name) = opname(u16::from(instruction.opcode)) else {
            return false;
        };
        matches!(name, "JUMP_BACKWARD" | "JUMP_BACKWARD_NO_INTERRUPT")
            && instruction.jump_target().is_some_and(|target| target < instruction.offset)
    })
}

/// 整帧整数白名单（`DESIGN-JIT` §7）；表外 ⇒ 整帧拒绝。
///
/// 明确不收：`JUMP_IF_TRUE_OR_POP`／`JUMP_IF_FALSE_OR_POP`（`and`／`or` 的两条出口栈深不同，
/// 现有条件跳转假设两边同深）、任何会造非 int 的指令。
fn is_supported(name: &str) -> bool {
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
            | "JUMP_FORWARD"
            | "JUMP_BACKWARD"
            | "JUMP_BACKWARD_NO_INTERRUPT"
            | "TO_BOOL"
            | "COPY"
            | "SWAP"
            | "LOAD_GLOBAL"
            | "LOAD_ATTR"
            | "STORE_ATTR"
            | "PUSH_NULL"
            | "BINARY_SUBSCR"
            | "STORE_SUBSCR"
            | "CALL"
            | "UNARY_NEGATIVE"
            | "UNARY_INVERT"
            | "UNARY_NOT"
            | "POP_TOP"
            | "RETURN_VALUE"
    )
}

/// `BINARY_OP` 只接**精确 int**、结果仍是 int 的运算（`BC-39` 的名字口径）。
///
/// 不收：`NB_TRUE_DIVIDE`（可能是 float）、`NB_POWER`（大整数／float）、
/// `NB_MATRIX_MULTIPLY`（对象）；`NB_SUBSCR` 只接只读 list/tuple 精确 int（见 codegen）。
fn is_supported_binary(name: &str) -> bool {
    matches!(
        name,
        "NB_ADD"
            | "NB_SUBTRACT"
            | "NB_MULTIPLY"
            | "NB_FLOOR_DIVIDE"
            | "NB_REMAINDER"
            | "NB_AND"
            | "NB_OR"
            | "NB_XOR"
            | "NB_LSHIFT"
            | "NB_RSHIFT"
            | "NB_SUBSCR"
            | "NB_INPLACE_ADD"
            | "NB_INPLACE_SUBTRACT"
            | "NB_INPLACE_MULTIPLY"
            | "NB_INPLACE_FLOOR_DIVIDE"
            | "NB_INPLACE_REMAINDER"
            | "NB_INPLACE_AND"
            | "NB_INPLACE_OR"
            | "NB_INPLACE_XOR"
            | "NB_INPLACE_LSHIFT"
            | "NB_INPLACE_RSHIFT"
    )
}
