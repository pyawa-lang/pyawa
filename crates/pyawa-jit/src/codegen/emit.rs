// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
mod calls;
mod primitives;

use super::*;
use super::vars::Vars;

/// 生成整函数的 IR。
pub(super) fn build_function(
    func: &mut cranelift::codegen::ir::Function,
    builder_context: &mut FunctionBuilderContext,
    target: cranelift::codegen::isa::TargetFrontendConfig,
    plan: &Plan,
    analysis: &Analysis,
    attr_func: FuncRef,
    store_func: FuncRef,
    call_func: FuncRef,
    call_value_func: FuncRef,
    return_object_func: FuncRef,
    method_func: FuncRef,
    method_len_func: FuncRef,
    subscr_func: FuncRef,
    iter_func: FuncRef,
    store_subscr_func: FuncRef,
    intrinsic_func: FuncRef,
    intrinsics: &std::collections::HashMap<usize, u8>,
) -> Result<(), BlockReason> {
    let pointer = target.pointer_type();
    let mut builder = FunctionBuilder::new(func, builder_context);
    let trusted = MemFlagsData::trusted();

    // 中断回调：`extern "C" fn(不透明上下文) -> i64`（`0` ＝ 没中断）。
    let mut callback_signature = builder.func.signature.clone();
    callback_signature.params.clear();
    callback_signature.returns.clear();
    callback_signature.params.push(AbiParam::new(pointer));
    callback_signature.returns.push(AbiParam::new(types::I64));
    let interrupt_signature = builder.import_signature(callback_signature);

    let vars = Vars::declare(&mut builder, plan, pointer);

    // 帧入口块：函数的五个参数都从这里的块参数上取。
    let entry = builder.create_block();
    builder.append_block_params_for_function_params(entry);
    builder.switch_to_block(entry);
    let params = builder.block_params(entry).to_vec();
    let locals_ptr = params[0];
    let kinds_ptr = params[1];

    builder.def_var(vars.out, params[2]);
    builder.def_var(vars.globals, params[3]);
    builder.def_var(vars.code, params[4]);
    builder.def_var(vars.ctx, params[5]);
    builder.def_var(vars.interrupt, params[6]);

    // 影子局部：进场一次性搬到 SSA 变量里（循环体里不再碰内存）。
    for slot in 0..(plan.nlocals + plan.extra_locals) {
        let offset = i32::try_from(slot * 8).map_err(|_| BlockReason::Malformed)?;
        let payload = builder.ins().load(types::I64, trusted, locals_ptr, offset);
        let kind = builder.ins().load(types::I64, trusted, kinds_ptr, offset);
        builder.def_var(vars.local_payload[slot], payload);
        builder.def_var(vars.local_kind[slot], kind);
    }
    // 操作数栈初值：0（合法的字节码不会读到未定义的栈槽）。
    let zero = builder.ins().iconst(types::I64, 0);
    for variable in vars.stack_payload.iter().chain(vars.stack_kind.iter()) {
        builder.def_var(*variable, zero);
    }

    let mut blocks: HashMap<usize, Block> = HashMap::with_capacity(analysis.starts.len());
    for &start in &analysis.starts {
        blocks.insert(start, builder.create_block());
    }
    let bail = builder.create_block();
    let starts: HashSet<usize> = analysis.starts.iter().copied().collect();

    // 帧入口块只负责把参数搬进 SSA 变量，之后跳到第一个真块（块参数只在 `entry` 上）。
    let first_block = *blocks.get(&analysis.starts[0]).ok_or(BlockReason::Malformed)?;
    builder.ins().jump(first_block, &[]);

    let mut emitter = Emitter {
        builder,
        vars,
        plan,
        blocks,
        bail,
        interrupt_signature,
        attr_func,
        store_func,
        call_func,
        call_value_func,
        return_object_func,
        method_func,
        method_len_func,
        subscr_func,
        iter_func,
        store_subscr_func,
        intrinsic_func,
        intrinsics,
        locals_ptr,
        kinds_ptr,
        trusted,
    };

    for &start in &analysis.starts {
        let block = emitter.blocks[&start];
        emitter.builder.switch_to_block(block);
        let mut index = analysis.index_of[&start];
        loop {
            let instruction = emitter.plan.instructions[index];
            if instruction.offset != start && starts.contains(&instruction.offset) {
                let next_block = emitter.blocks[&instruction.offset];
                emitter.builder.ins().jump(next_block, &[]);
                break;
            }
            let name =
                opcode::opname(u16::from(instruction.opcode)).ok_or(BlockReason::Malformed)?;
            let sp = analysis.sp_before[&instruction.offset];
            match name {
                "POP_JUMP_IF_TRUE" | "POP_JUMP_IF_FALSE" => {
                    let target = instruction.jump_target().ok_or(BlockReason::Malformed)?;
                    let next = emitter
                        .plan
                        .instructions
                        .get(index + 1)
                        .ok_or(BlockReason::Malformed)?;
                    emitter.emit_conditional(name, sp, target, next.offset)?;
                    break;
                }
                "JUMP_FORWARD" => {
                    // 无条件前跳（`if` 体结束、`break`、`continue` 跳出口）。不落穿、不轮询中断。
                    let target = instruction.jump_target().ok_or(BlockReason::Malformed)?;
                    let block = *emitter.blocks.get(&target).ok_or(BlockReason::Malformed)?;
                    emitter.builder.ins().jump(block, &[]);
                    break;
                }
                "JUMP_BACKWARD" | "JUMP_BACKWARD_NO_INTERRUPT" => {
                    let target = instruction.jump_target().ok_or(BlockReason::Malformed)?;
                    emitter.emit_back_edge(target);
                    break;
                }
                "RETURN_VALUE" => {
                    emitter.emit_return(sp);
                    break;
                }
                "CALL" => {
                    if let Some((_, _, name_index, _)) = emitter
                        .plan
                        .general_method_calls
                        .iter()
                        .find(|(_, call, _, _)| *call == instruction.offset)
                    {
                        let discard = emitter
                            .plan
                            .instructions
                            .get(index + 1)
                            .map(|next| opcode::opname(u16::from(next.opcode)) == Some("POP_TOP"))
                            .unwrap_or(false);
                        emitter.emit_method_call(&instruction, sp, *name_index, discard)?;
                        if discard {
                            index += 2;
                            continue;
                        }
                        break;
                    }
                    if let Some((_, _, method)) = emitter
                        .plan
                        .method_calls
                        .iter()
                        .find(|(_, call, _)| *call == instruction.offset)
                    {
                        emitter.emit_intrinsic(*method, sp)?;
                        index += 1;
                        continue;
                    }
                    if let Some(intrinsic) = emitter.intrinsics.get(&instruction.offset) {
                        emitter.emit_intrinsic(*intrinsic, sp)?;
                        index += 1;
                        continue;
                    }
                    if emitter.plan.value_calls.contains(&instruction.offset) {
                        emitter.emit_value_call(&instruction, sp)?;
                        index += 1;
                        continue;
                    }
                    let discard = emitter
                        .plan
                        .instructions
                        .get(index + 1)
                        .map(|next| opcode::opname(u16::from(next.opcode)) == Some("POP_TOP"))
                        .unwrap_or(false);
                    if discard {
                        // 丢弃结果后若返回一个局部，调用**前**先确认它是 int/bool：
                        // 不满足就回落（此时还没有任何副作用）。
                        if let Some(load) = emitter.plan.instructions.get(index + 2) {
                            if matches!(
                                opcode::opname(u16::from(load.opcode)),
                                Some("LOAD_FAST" | "LOAD_FAST_BORROW")
                            ) {
                                let slot = load.oparg as usize;
                                if slot >= emitter.vars.local_kind.len() {
                                    return Err(BlockReason::Malformed);
                                }
                                let kind = emitter.builder.use_var(emitter.vars.local_kind[slot]);
                                emitter.ensure_intlike(kind);
                            }
                        }
                        emitter.emit_call(&instruction, sp, true)?;
                        index += 2;
                        continue;
                    }
                    emitter.emit_call(&instruction, sp, false)?;
                    break;
                }
                _ => {
                    if name == "BINARY_OP"
                        && emitter.plan.add_len_tails.contains(&instruction.offset)
                    {
                        emitter.emit_add_len_tail(&instruction, sp)?;
                        break;
                    }
                    if name == "BINARY_OP"
                        && emitter.plan.mul_len_tails.contains(&instruction.offset)
                    {
                        emitter.emit_mul_len_tail(&instruction, sp)?;
                        break;
                    }
                    if name == "LOAD_ATTR" {
                        if let Some((_, _, _, method_name)) = emitter
                            .plan
                            .method_len_tails
                            .iter()
                            .find(|(load, _, _, _)| *load == instruction.offset)
                        {
                            emitter.emit_method_len_tail(sp, *method_name)?;
                            break;
                        }
                    }
                    emitter.emit_simple(&instruction, sp)?;
                    index += 1;
                    if index == emitter.plan.instructions.len() {
                        // 码元走完还没 `RETURN_VALUE`：尾部不可达，直接回落。
                        let zero = emitter.builder.ins().iconst(types::I64, TAG_FALLBACK as i64);
                        emitter.builder.ins().return_(&[zero]);
                        break;
                    }
                }
            }
        }
    }

    // 共享 bail 块：所有守卫失败都跳到这里，返回 0（Rust 侧让解释器重跑整帧）。
    emitter.builder.switch_to_block(bail);
    let zero = emitter.builder.ins().iconst(types::I64, TAG_FALLBACK as i64);
    emitter.builder.ins().return_(&[zero]);

    emitter.builder.seal_all_blocks();
    emitter.builder.finalize(target);
    Ok(())
}


/// IR 生成器（把 `builder` 与形状数据绑在一起，省掉一长串参数）。
struct Emitter<'a, 'b> {
    builder: FunctionBuilder<'a>,
    vars: Vars,
    plan: &'b Plan,
    blocks: HashMap<usize, Block>,
    bail: Block,
    interrupt_signature: SigRef,
    attr_func: FuncRef,
    store_func: FuncRef,
    call_func: FuncRef,
    call_value_func: FuncRef,
    return_object_func: FuncRef,
    method_func: FuncRef,
    method_len_func: FuncRef,
    subscr_func: FuncRef,
    iter_func: FuncRef,
    store_subscr_func: FuncRef,
    intrinsic_func: FuncRef,
    intrinsics: &'b std::collections::HashMap<usize, u8>,
    locals_ptr: Value,
    kinds_ptr: Value,
    trusted: MemFlagsData,
}

