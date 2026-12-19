// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

impl Emitter<'_, '_> {
    /// 方法调用：把 object/实参拷到影子数组尾部，交给 `call_method` helper。
    pub(super) fn emit_method_call(
        &mut self,
        instruction: &Instruction,
        sp: usize,
        name_index: usize,
        discard: bool,
    ) -> Result<(), BlockReason> {
        let nargs = instruction.oparg as usize;
        if nargs > CALL_SCRATCH {
            return Err(BlockReason::UnsupportedInstruction);
        }
        let object_slot = sp
            .checked_sub(nargs + 2)
            .ok_or(BlockReason::Malformed)?;
        let base = self.total_locals() + 1;
        for argument in 0..nargs {
            let slot = sp - nargs + argument;
            let payload = self.builder.use_var(self.vars.stack_payload[slot]);
            let kind = self.builder.use_var(self.vars.stack_kind[slot]);
            let offset =
                i32::try_from((base + argument) * 8).map_err(|_| BlockReason::Malformed)?;
            let address = self.builder.ins().iadd_imm_s(self.locals_ptr, i64::from(offset));
            self.builder.ins().store(self.trusted, payload, address, 0);
            let kind_address =
                self.builder.ins().iadd_imm_s(self.kinds_ptr, i64::from(offset));
            self.builder.ins().store(self.trusted, kind, kind_address, 0);
        }
        let object_payload = self.builder.use_var(self.vars.stack_payload[object_slot]);
        let object_kind = self.builder.use_var(self.vars.stack_kind[object_slot]);
        let base_offset = i32::try_from(base * 8).map_err(|_| BlockReason::Malformed)?;
        let args_payload = self
            .builder
            .ins()
            .iadd_imm_s(self.locals_ptr, i64::from(base_offset));
        let args_kinds = self
            .builder
            .ins()
            .iadd_imm_s(self.kinds_ptr, i64::from(base_offset));
        let nargs_value = self.builder.ins().iconst(types::I64, nargs as i64);
        let name = self.builder.ins().iconst(types::I64, name_index as i64);
        let out = if discard {
            self.builder.ins().iconst(types::I64, 0)
        } else {
            self.builder.use_var(self.vars.out)
        };
        let ctx = self.builder.use_var(self.vars.ctx);
        let code = self.builder.use_var(self.vars.code);
        let call = self.builder.ins().call(
            self.method_func,
            &[
                ctx,
                code,
                object_payload,
                object_kind,
                name,
                args_payload,
                args_kinds,
                nargs_value,
                out,
            ],
        );
        let tag = self.builder.inst_results(call)[0];
        if !discard {
            self.builder.ins().return_(&[tag]);
            return Ok(());
        }
        let zero = self.builder.ins().iconst(types::I64, 0);
        let fallback = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(fallback);
        let four = self.builder.ins().iconst(types::I64, 4);
        let raised = self.builder.ins().icmp(IntCC::Equal, tag, four);
        let ret = self.builder.create_block();
        let cont = self.builder.create_block();
        self.builder.ins().brif(raised, ret, &[], cont, &[]);
        self.builder.switch_to_block(ret);
        self.builder.ins().return_(&[tag]);
        self.builder.switch_to_block(cont);
        Ok(())
    }

    /// 纯帧非尾调用的结果回 JIT 值栈（仅 int/bool；对象结果已由 helper 释放并回落）。
    pub(super) fn emit_value_call(&mut self, instruction: &Instruction, sp: usize) -> Result<(), BlockReason> {
        let nargs = instruction.oparg as usize;
        if nargs > CALL_SCRATCH {
            return Err(BlockReason::UnsupportedInstruction);
        }
        let callable = sp.checked_sub(nargs + 2).ok_or(BlockReason::Malformed)?;
        let base = self.total_locals() + 1;
        for argument in 0..nargs {
            let slot = sp - nargs + argument;
            let payload = self.builder.use_var(self.vars.stack_payload[slot]);
            let kind = self.builder.use_var(self.vars.stack_kind[slot]);
            let offset = i32::try_from((base + argument) * 8).map_err(|_| BlockReason::Malformed)?;
            let address = self.builder.ins().iadd_imm_s(self.locals_ptr, i64::from(offset));
            self.builder.ins().store(self.trusted, payload, address, 0);
            let kind_address = self.builder.ins().iadd_imm_s(self.kinds_ptr, i64::from(offset));
            self.builder.ins().store(self.trusted, kind, kind_address, 0);
        }
        let callable_payload = self.builder.use_var(self.vars.stack_payload[callable]);
        let callable_kind = self.builder.use_var(self.vars.stack_kind[callable]);
        let base_offset = i32::try_from(base * 8).map_err(|_| BlockReason::Malformed)?;
        let args_payload = self.builder.ins().iadd_imm_s(self.locals_ptr, i64::from(base_offset));
        let args_kinds = self.builder.ins().iadd_imm_s(self.kinds_ptr, i64::from(base_offset));
        let nargs_value = self.builder.ins().iconst(types::I64, nargs as i64);
        let out = self.builder.use_var(self.vars.out);
        let ctx = self.builder.use_var(self.vars.ctx);
        let code = self.builder.use_var(self.vars.code);
        let call = self.builder.ins().call(
            self.call_value_func,
            &[ctx, code, callable_payload, callable_kind, args_payload, args_kinds, nargs_value, out],
        );
        let tag = self.builder.inst_results(call)[0];
        let zero = self.builder.ins().iconst(types::I64, 0);
        let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(bad);
        let four = self.builder.ins().iconst(types::I64, 4);
        let raised = self.builder.ins().icmp(IntCC::Equal, tag, four);
        let ret = self.builder.create_block();
        let cont = self.builder.create_block();
        self.builder.ins().brif(raised, ret, &[], cont, &[]);
        self.builder.switch_to_block(ret);
        self.builder.ins().return_(&[tag]);
        self.builder.switch_to_block(cont);
        let one = self.builder.ins().iconst(types::I64, 1);
        let two = self.builder.ins().iconst(types::I64, 2);
        let is_int = self.builder.ins().icmp(IntCC::Equal, tag, one);
        let is_bool = self.builder.ins().icmp(IntCC::Equal, tag, two);
        let int_kind = self.builder.ins().iconst(types::I64, 0);
        let bool_kind = self.builder.ins().iconst(types::I64, 1);
        let object_kind = self.builder.ins().iconst(types::I64, 3);
        let bool_or_object = self.builder.ins().select(is_bool, bool_kind, object_kind);
        let kind = self.builder.ins().select(is_int, int_kind, bool_or_object);
        let payload = self.builder.ins().load(types::I64, self.trusted, out, 0);
        self.push(callable, payload, kind);
        Ok(())
    }

    /// 调用：把 callable 与实参拷到影子数组尾部，交给 `call_tail` helper。
    ///
    /// `discard=false`：尾调用，标签直接 `return`；
    /// `discard=true`：丢弃结果（`out=null`），成功继续、异常返回标签，**调用后不回落**。
    pub(super) fn emit_call(
        &mut self,
        instruction: &Instruction,
        sp: usize,
        discard: bool,
    ) -> Result<(), BlockReason> {
        let nargs = instruction.oparg as usize;
        if nargs > CALL_SCRATCH {
            return Err(BlockReason::UnsupportedInstruction);
        }
        // 标准调用协议：`[callable, NULL, args...]`；NULL 不传给被调方。
        let callable = sp
            .checked_sub(nargs + 2)
            .ok_or(BlockReason::Malformed)?;
        let base = self.total_locals() + 1;
        for argument in 0..nargs {
            let slot = sp - nargs + argument;
            let payload = self.builder.use_var(self.vars.stack_payload[slot]);
            let kind = self.builder.use_var(self.vars.stack_kind[slot]);
            let offset = i32::try_from((base + argument) * 8)
                .map_err(|_| BlockReason::Malformed)?;
            let address = self.builder.ins().iadd_imm_s(self.locals_ptr, i64::from(offset));
            self.builder.ins().store(self.trusted, payload, address, 0);
            let kind_address =
                self.builder.ins().iadd_imm_s(self.kinds_ptr, i64::from(offset));
            self.builder.ins().store(self.trusted, kind, kind_address, 0);
        }
        let callable_payload = self.builder.use_var(self.vars.stack_payload[callable]);
        let callable_kind = self.builder.use_var(self.vars.stack_kind[callable]);
        let base_offset = i32::try_from(base * 8).map_err(|_| BlockReason::Malformed)?;
        let args_payload = self
            .builder
            .ins()
            .iadd_imm_s(self.locals_ptr, i64::from(base_offset));
        let args_kinds = self
            .builder
            .ins()
            .iadd_imm_s(self.kinds_ptr, i64::from(base_offset));
        let nargs_value = self.builder.ins().iconst(types::I64, nargs as i64);
        let out = if discard {
            self.builder.ins().iconst(types::I64, 0)
        } else {
            self.builder.use_var(self.vars.out)
        };
        let ctx = self.builder.use_var(self.vars.ctx);
        let code = self.builder.use_var(self.vars.code);
        let call = self.builder.ins().call(
            self.call_func,
            &[
                ctx,
                code,
                callable_payload,
                callable_kind,
                args_payload,
                args_kinds,
                nargs_value,
                out,
            ],
        );
        let tag = self.builder.inst_results(call)[0];
        if !discard {
            self.builder.ins().return_(&[tag]);
            return Ok(());
        }
        // 0 = 调用前就不可接（无副作用）⇒ 安全回落；4 = 异常 ⇒ 直接把标签交回执行器。
        let zero = self.builder.ins().iconst(types::I64, 0);
        let fallback = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(fallback);
        let four = self.builder.ins().iconst(types::I64, 4);
        let raised = self.builder.ins().icmp(IntCC::Equal, tag, four);
        let ret = self.builder.create_block();
        let cont = self.builder.create_block();
        self.builder.ins().brif(raised, ret, &[], cont, &[]);
        self.builder.switch_to_block(ret);
        self.builder.ins().return_(&[tag]);
        self.builder.switch_to_block(cont);
        Ok(())
    }

    /// `POP_JUMP_IF_TRUE`／`POP_JUMP_IF_FALSE`：弹出真值，按非零分流。
    pub(super) fn emit_conditional(
        &mut self,
        name: &str,
        sp: usize,
        target: usize,
        fall_through: usize,
    ) -> Result<(), BlockReason> {
        let (payload, kind) = self.pop(sp);
        self.ensure_intlike(kind);
        let zero = self.builder.ins().iconst(types::I64, 0);
        let truth = self.builder.ins().icmp(IntCC::NotEqual, payload, zero);
        let taken = *self.blocks.get(&target).ok_or(BlockReason::Malformed)?;
        let fall = *self.blocks.get(&fall_through).ok_or(BlockReason::Malformed)?;
        if name == "POP_JUMP_IF_TRUE" {
            self.builder.ins().brif(truth, taken, &[], fall, &[]);
        } else {
            self.builder.ins().brif(truth, fall, &[], taken, &[]);
        }
        Ok(())
    }

    /// 回边：先轮询中断，再跳回循环头。
    pub(super) fn emit_back_edge(&mut self, target: usize) {
        self.guard_interrupt();
        let block = self.blocks[&target];
        self.builder.ins().jump(block, &[]);
    }

    /// `RETURN_VALUE`：按运行时的种类字把结果分成 `int`／`bool` 两种标签送出。
    pub(super) fn emit_return(&mut self, sp: usize) {
        let (payload, kind) = self.pop(sp);
        if self.plan.writeback_locals {
            // loop-region：机器码在 SSA 里算局部，退出前必须写回影子数组，解释器才能接手。
            for slot in 0..self.total_locals() {
                let payload = self.builder.use_var(self.vars.local_payload[slot]);
                let kind = self.builder.use_var(self.vars.local_kind[slot]);
                let offset = (slot * 8) as i32;
                self.builder.ins().store(self.trusted, payload, self.locals_ptr, offset);
                self.builder.ins().store(self.trusted, kind, self.kinds_ptr, offset);
            }
        }
        let out = self.builder.use_var(self.vars.out);
        let is_bool = {
            let one = self.kind(KIND_BOOL);
            self.builder.ins().icmp(IntCC::Equal, kind, one)
        };
        let int_block = self.builder.create_block();
        let bool_block = self.builder.create_block();
        self.builder.ins().brif(is_bool, bool_block, &[], int_block, &[]);

        self.builder.switch_to_block(bool_block);
        self.builder.ins().store(self.trusted, payload, out, 0);
        let tag = self.builder.ins().iconst(types::I64, TAG_BOOL as i64);
        self.builder.ins().return_(&[tag]);

        self.builder.switch_to_block(int_block);
        let is_int = {
            let zero = self.kind(KIND_INT);
            self.builder.ins().icmp(IntCC::Equal, kind, zero)
        };
        let int_store = self.builder.create_block();
        let object_block = self.builder.create_block();
        self.builder.ins().brif(is_int, int_store, &[], object_block, &[]);
        self.builder.switch_to_block(int_store);
        self.builder.ins().store(self.trusted, payload, out, 0);
        let tag = self.builder.ins().iconst(types::I64, TAG_INT as i64);
        self.builder.ins().return_(&[tag]);

        self.builder.switch_to_block(object_block);
        let ctx = self.builder.use_var(self.vars.ctx);
        let call = self.builder.ins().call(self.return_object_func, &[ctx, payload]);
        let transferred = self.builder.inst_results(call)[0];
        self.builder.ins().store(self.trusted, transferred, out, 0);
        let tag = self.builder.ins().iconst(types::I64, TAG_OBJECT as i64);
        self.builder.ins().return_(&[tag]);
    }
}
