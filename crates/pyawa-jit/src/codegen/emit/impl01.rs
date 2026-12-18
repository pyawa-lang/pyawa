// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

impl Emitter<'_, '_> {
    pub(super) fn total_locals(&self) -> usize {
        self.plan.nlocals + self.plan.extra_locals
    }

    /// 压一个值对到操作数栈的第 `sp` 槽。
    pub(super) fn push(&mut self, sp: usize, payload: Value, kind: Value) {
        self.builder.def_var(self.vars.stack_payload[sp], payload);
        self.builder.def_var(self.vars.stack_kind[sp], kind);
    }

    /// 从操作数栈顶（第 `sp - 1` 槽）取一个值对。
    pub(super) fn pop(&mut self, sp: usize) -> (Value, Value) {
        (
            self.builder.use_var(self.vars.stack_payload[sp - 1]),
            self.builder.use_var(self.vars.stack_kind[sp - 1]),
        )
    }

    /// 种类字常量（`0`／`1`）。
    pub(super) fn kind(&mut self, kind: i64) -> Value {
        self.builder.ins().iconst(types::I64, kind)
    }

    /// 读局部槽：先查种类字，`2`（未绑定）⇒ 跳到 bail。
    pub(super) fn load_local(&mut self, sp: usize, slot: usize) {
        let kind = self.builder.use_var(self.vars.local_kind[slot]);
        let unbound = self.kind(KIND_UNBOUND);
        let is_unbound = self.builder.ins().icmp(IntCC::Equal, kind, unbound);
        let ok = self.builder.create_block();
        self.builder.ins().brif(is_unbound, self.bail, &[], ok, &[]);
        self.builder.switch_to_block(ok);
        let payload = self.builder.use_var(self.vars.local_payload[slot]);
        self.push(sp, payload, kind);
    }

    /// 写局部槽：载荷与种类字一起落。
    pub(super) fn store_local(&mut self, sp: usize, slot: usize) {
        let (payload, kind) = self.pop(sp);
        self.builder.def_var(self.vars.local_payload[slot], payload);
        self.builder.def_var(self.vars.local_kind[slot], kind);
    }

    /// 条件为真 ⇒ 跳到 bail（守卫失败，整帧交回解释器）。
    pub(super) fn bail_if(&mut self, condition: Value) {
        let ok = self.builder.create_block();
        self.builder.ins().brif(condition, self.bail, &[], ok, &[]);
        self.builder.switch_to_block(ok);
    }

    /// 整数运算的操作数只接 `int`/`bool`（kind 0/1）；对象/未绑定一律回落。
    pub(super) fn ensure_intlike(&mut self, kind: Value) {
        let zero = self.builder.ins().iconst(types::I64, 0);
        let one = self.builder.ins().iconst(types::I64, 1);
        let a = self.builder.ins().icmp(IntCC::Equal, kind, zero);
        let b = self.builder.ins().icmp(IntCC::Equal, kind, one);
        let ok = self.builder.ins().bor(a, b);
        let one8 = self.builder.ins().iconst(types::I8, 1);
        let bad = self.builder.ins().bxor(ok, one8);
        self.bail_if(bad);
    }

    /// 只接**精确 int**（`bool` 也不算；`STORE_ATTR` 的值不能把 `True` 写成 `1`）。
    pub(super) fn ensure_int(&mut self, kind: Value) {
        let zero = self.kind(0);
        let ok = self.builder.ins().icmp(IntCC::Equal, kind, zero);
        let one8 = self.builder.ins().iconst(types::I8, 1);
        let bad = self.builder.ins().bxor(ok, one8);
        self.bail_if(bad);
    }

    /// `LOAD_ATTR` 的 base 必须是对象句柄。
    pub(super) fn ensure_object(&mut self, kind: Value) {
        let object = self.kind(KIND_OBJECT);
        let ok = self.builder.ins().icmp(IntCC::Equal, kind, object);
        let one8 = self.builder.ins().iconst(types::I8, 1);
        let bad = self.builder.ins().bxor(ok, one8);
        self.bail_if(bad);
    }

    /// 纯内建 `len`/`abs`：调用 helper，把 int 结果压回 callable 槽；无副作用。
    pub(super) fn emit_method_len_tail(&mut self, sp: usize, name_index: usize) -> Result<(), BlockReason> {
        let object_slot = sp - 1;
        let object_payload = self.builder.use_var(self.vars.stack_payload[object_slot]);
        let object_kind = self.builder.use_var(self.vars.stack_kind[object_slot]);
        let name = self.builder.ins().iconst(types::I64, name_index as i64);
        let out = self.builder.use_var(self.vars.out);
        let ctx = self.builder.use_var(self.vars.ctx);
        let code = self.builder.use_var(self.vars.code);
        let call = self.builder.ins().call(
            self.method_len_func,
            &[ctx, code, object_payload, object_kind, name, out],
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
        let tag = self.builder.ins().iconst(types::I64, TAG_INT as i64);
        self.builder.ins().return_(&[tag]);
        Ok(())
    }

    pub(super) fn emit_mul_len_tail(
        &mut self,
        instruction: &Instruction,
        sp: usize,
    ) -> Result<(), BlockReason> {
        let (right, right_kind) = self.pop(sp);
        let (left, left_kind) = self.pop(sp - 1);
        let scratch_offset = (self.total_locals() * 8 + 48) as i64;
        let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
        let ctx = self.builder.use_var(self.vars.ctx);
        let id = self.builder.ins().iconst(types::I64, 25);
        let zero = self.builder.ins().iconst(types::I64, 0);
        let call = self.builder.ins().call(
            self.intrinsic_func,
            &[ctx, id, left, left_kind, right, right_kind, zero, zero, scratch],
        );
        let tag = self.builder.inst_results(call)[0];
        let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(bad);
        let value = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
        let out = self.builder.use_var(self.vars.out);
        self.builder.ins().store(self.trusted, value, out, 0);
        let tag = self.builder.ins().iconst(types::I64, TAG_INT as i64);
        self.builder.ins().return_(&[tag]);
        let _ = instruction;
        Ok(())
    }

    pub(super) fn emit_add_len_tail(
        &mut self,
        instruction: &Instruction,
        sp: usize,
    ) -> Result<(), BlockReason> {
        let (right, right_kind) = self.pop(sp);
        let (left, left_kind) = self.pop(sp - 1);
        let scratch_offset = (self.total_locals() * 8 + 40) as i64;
        let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
        let ctx = self.builder.use_var(self.vars.ctx);
        let id = self.builder.ins().iconst(types::I64, 24);
        let zero = self.builder.ins().iconst(types::I64, 0);
        let call = self.builder.ins().call(
            self.intrinsic_func,
            &[ctx, id, left, left_kind, right, right_kind, zero, zero, scratch],
        );
        let tag = self.builder.inst_results(call)[0];
        let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(bad);
        let value = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
        let out = self.builder.use_var(self.vars.out);
        self.builder.ins().store(self.trusted, value, out, 0);
        let tag = self.builder.ins().iconst(types::I64, TAG_INT as i64);
        self.builder.ins().return_(&[tag]);
        let _ = instruction;
        Ok(())
    }

    /// `COMPARE_OP` 统一走 intrinsic helper（int/bool 与精确 str；其它对象回落）。
    pub(super) fn emit_compare_intrinsic(
        &mut self,
        id: u8,
        left: Value,
        left_kind: Value,
        right: Value,
        right_kind: Value,
        sp: usize,
    ) -> Result<(), BlockReason> {
        let scratch_offset = (self.total_locals() * 8 + 16) as i64;
        let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
        let ctx = self.builder.use_var(self.vars.ctx);
        let id = self.builder.ins().iconst(types::I64, i64::from(id));
        let zero = self.builder.ins().iconst(types::I64, 0);
        let call = self.builder.ins().call(
            self.intrinsic_func,
            &[ctx, id, left, left_kind, right, right_kind, zero, zero, scratch],
        );
        let tag = self.builder.inst_results(call)[0];
        let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(bad);
        let payload = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
        let kind = self.kind(KIND_BOOL);
        self.push(sp - 2, payload, kind);
        Ok(())
    }

    pub(super) fn emit_intrinsic(&mut self, intrinsic: u8, sp: usize) -> Result<(), BlockReason> {
        let arity = crate::predicate::intrinsic_arity(intrinsic);
        if sp < arity + 2 {
            return Err(BlockReason::Malformed);
        }
        let (first, result_slot) = if arity == 0 {
            (sp - 2, sp - 2)
        } else {
            (sp - arity, sp - arity - 2)
        };
        let a_payload = self.builder.use_var(self.vars.stack_payload[first]);
        let a_kind = self.builder.use_var(self.vars.stack_kind[first]);
        let (b_payload, b_kind) = if arity >= 2 {
            (
                self.builder.use_var(self.vars.stack_payload[first + 1]),
                self.builder.use_var(self.vars.stack_kind[first + 1]),
            )
        } else {
            (
                self.builder.ins().iconst(types::I64, 0),
                self.builder.ins().iconst(types::I64, 0),
            )
        };
        let (c_payload, c_kind) = if arity == 3 {
            (
                self.builder.use_var(self.vars.stack_payload[first + 2]),
                self.builder.use_var(self.vars.stack_kind[first + 2]),
            )
        } else {
            (
                self.builder.ins().iconst(types::I64, 0),
                self.builder.ins().iconst(types::I64, 0),
            )
        };
        let scratch_offset = (self.total_locals() * 8 + 8) as i64;
        let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
        let ctx = self.builder.use_var(self.vars.ctx);
        let id = self.builder.ins().iconst(types::I64, i64::from(intrinsic));
        let call = self.builder.ins().call(
            self.intrinsic_func,
            &[ctx, id, a_payload, a_kind, b_payload, b_kind, c_payload, c_kind, scratch],
        );
        let tag = self.builder.inst_results(call)[0];
        let zero = self.builder.ins().iconst(types::I64, 0);
        let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(bad);
        let value = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
        let kind = self.kind(if crate::predicate::intrinsic_result_is_bool(intrinsic) {
            KIND_BOOL
        } else {
            KIND_INT
        });
        self.push(result_slot, value, kind);
        Ok(())
    }

    /// `NB_SUBSCR`：只读 list/tuple 的精确 int 元素（失败整帧回落）。
    pub(super) fn emit_subscr(
        &mut self,
        container: Value,
        container_kind: Value,
        index: Value,
        index_kind: Value,
        sp: usize,
        iter: bool,
    ) -> Result<(), BlockReason> {
        self.ensure_object(container_kind);
        let scratch_offset = (self.total_locals() * 8) as i64;
        let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
        let ctx = self.builder.use_var(self.vars.ctx);
        let call = self.builder.ins().call(
            if iter { self.iter_func } else { self.subscr_func },
            &[ctx, container, index, index_kind, scratch],
        );
        let tag = self.builder.inst_results(call)[0];
        let zero = self.builder.ins().iconst(types::I64, 0);
        let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
        self.bail_if(bad);
        let value = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
        let kind = if iter {
            let one = self.builder.ins().iconst(types::I64, 1);
            let is_int = self.builder.ins().icmp(IntCC::Equal, tag, one);
            let int_kind = self.kind(KIND_INT);
            let object_kind = self.kind(KIND_OBJECT);
            self.builder.ins().select(is_int, int_kind, object_kind)
        } else {
            self.kind(KIND_INT)
        };
        self.push(sp - 2, value, kind);
        Ok(())
    }

    /// Python `//` 与 `%`：向负无穷取整，余数符号跟除数。
    ///
    /// `i64::MIN / -1` 会让 `sdiv` 硬件 trap，除零要抛 `ZeroDivisionError` ⇒ 这两种都回落。
    pub(super) fn emit_divmod(&mut self, left: Value, right: Value, want_quotient: bool) -> Value {
        let zero = self.builder.ins().iconst(types::I64, 0);
        let div_zero = self.builder.ins().icmp(IntCC::Equal, right, zero);
        self.bail_if(div_zero);
        let min = self.builder.ins().iconst(types::I64, i64::MIN);
        let neg_one = self.builder.ins().iconst(types::I64, -1);
        let is_min = self.builder.ins().icmp(IntCC::Equal, left, min);
        let is_neg_one = self.builder.ins().icmp(IntCC::Equal, right, neg_one);
        let traps = self.builder.ins().band(is_min, is_neg_one);
        self.bail_if(traps);
        let quotient_trunc = self.builder.ins().sdiv(left, right);
        let remainder_trunc = self.builder.ins().srem(left, right);
        let remainder_nonzero =
            self.builder.ins().icmp(IntCC::NotEqual, remainder_trunc, zero);
        let remainder_negative =
            self.builder.ins().icmp(IntCC::SignedLessThan, remainder_trunc, zero);
        let divisor_negative = self.builder.ins().icmp(IntCC::SignedLessThan, right, zero);
        let sign_differs = self.builder.ins().bxor(remainder_negative, divisor_negative);
        let adjust = self.builder.ins().band(remainder_nonzero, sign_differs);
        let one = self.builder.ins().iconst(types::I64, 1);
        let quotient_floor = self.builder.ins().isub(quotient_trunc, one);
        let remainder_floor = self.builder.ins().iadd(remainder_trunc, right);
        let quotient = self.builder.ins().select(adjust, quotient_floor, quotient_trunc);
        let remainder = self.builder.ins().select(adjust, remainder_floor, remainder_trunc);
        if want_quotient { quotient } else { remainder }
    }

    /// Python 移位。移位量不在 `0..63`，或左移结果装不进 `i64` ⇒ 回落（大整数）。
    pub(super) fn emit_shift(&mut self, left: Value, right: Value, leftward: bool) -> Value {
        let zero = self.builder.ins().iconst(types::I64, 0);
        let limit = self.builder.ins().iconst(types::I64, 63);
        let negative = self.builder.ins().icmp(IntCC::SignedLessThan, right, zero);
        let too_wide = self.builder.ins().icmp(IntCC::SignedGreaterThanOrEqual, right, limit);
        let illegal = self.builder.ins().bor(negative, too_wide);
        self.bail_if(illegal);
        if leftward {
            let shifted = self.builder.ins().ishl(left, right);
            let back = self.builder.ins().sshr(shifted, right);
            let overflowed = self.builder.ins().icmp(IntCC::NotEqual, back, left);
            self.bail_if(overflowed);
            shifted
        } else {
            self.builder.ins().sshr(left, right)
        }
    }

    /// 溢出（`s*_overflow` 的第二返回值非 0）⇒ 跳到 bail。
    pub(super) fn guard_overflow(&mut self, overflow: Value) {
        let zero = self.builder.ins().iconst(types::I8, 0);
        let overflowed = self.builder.ins().icmp(IntCC::NotEqual, overflow, zero);
        let ok = self.builder.create_block();
        self.builder.ins().brif(overflowed, self.bail, &[], ok, &[]);
        self.builder.switch_to_block(ok);
    }

    /// 回边中断轮询：调一次不透明回调，非 0 ⇒ 跳到 bail（解释器立刻抛 `Interrupted`）。
    pub(super) fn guard_interrupt(&mut self) {
        let context = self.builder.use_var(self.vars.ctx);
        let callback = self.builder.use_var(self.vars.interrupt);
        let call = self.builder.ins().call_indirect(self.interrupt_signature, callback, &[context]);
        let flag = self.builder.inst_results(call)[0];
        let zero = self.builder.ins().iconst(types::I64, 0);
        let hit = self.builder.ins().icmp(IntCC::NotEqual, flag, zero);
        let ok = self.builder.create_block();
        self.builder.ins().brif(hit, self.bail, &[], ok, &[]);
        self.builder.switch_to_block(ok);
    }

    /// 非终结指令。
    pub(super) fn emit_simple(&mut self, instruction: &Instruction, sp: usize) -> Result<(), BlockReason> {
        let name = opcode::opname(u16::from(instruction.opcode)).ok_or(BlockReason::Malformed)?;
        match name {
            "RESUME" | "NOP" | "NOT_TAKEN" => {}
            "PUSH_NULL" => {
                let payload = self.builder.ins().iconst(types::I64, 0);
                let kind = self.kind(KIND_NULL);
                self.push(sp, payload, kind);
            }
            "LOAD_SMALL_INT" => {
                let payload = self.builder.ins().iconst(types::I64, i64::from(instruction.oparg));
                let kind = self.kind(KIND_INT);
                self.push(sp, payload, kind);
            }
            "LOAD_GLOBAL" => {
                if let Some(intrinsic) = self.intrinsics.get(&instruction.offset) {
                    let payload = self.builder.ins().iconst(types::I64, i64::from(*intrinsic));
                    let kind = self.kind(KIND_INTRINSIC);
                    self.push(sp, payload, kind);
                    let null_payload = self.builder.ins().iconst(types::I64, 0);
                    let null_kind = self.kind(KIND_NULL);
                    self.push(sp + 1, null_payload, null_kind);
                    return Ok(());
                }
                let name_index = (instruction.oparg >> 1) as usize;
                if instruction.oparg & 1 != 0 {
                    if let Some((_, pointer)) = self
                        .plan
                        .builtin_callables
                        .iter()
                        .find(|(index, _)| *index == name_index)
                    {
                        let payload = self.builder.ins().iconst(types::I64, *pointer as i64);
                        let kind = self.kind(KIND_OBJECT);
                        self.push(sp, payload, kind);
                        let null_payload = self.builder.ins().iconst(types::I64, 0);
                        let null_kind = self.kind(KIND_NULL);
                        self.push(sp + 1, null_payload, null_kind);
                        return Ok(());
                    }
                    if self
                        .plan
                        .object_globals
                        .iter()
                        .any(|index| *index == name_index)
                    {
                        let slot = crate::analysis::global_slot(self.plan, name_index)
                            .ok_or(BlockReason::Malformed)?;
                        let offset =
                            i32::try_from(slot * 8).map_err(|_| BlockReason::Malformed)?;
                        let globals = self.builder.use_var(self.vars.globals);
                        let payload =
                            self.builder.ins().load(types::I64, self.trusted, globals, offset);
                        let kind = self.kind(KIND_OBJECT);
                        self.push(sp, payload, kind);
                        let null_payload = self.builder.ins().iconst(types::I64, 0);
                        let null_kind = self.kind(KIND_NULL);
                        self.push(sp + 1, null_payload, null_kind);
                        return Ok(());
                    }
                    return Err(BlockReason::UnsupportedInstruction);
                }
                let slot = crate::analysis::global_slot(self.plan, name_index)
                    .ok_or(BlockReason::Malformed)?;
                let offset = i32::try_from(slot * 8).map_err(|_| BlockReason::Malformed)?;
                let globals = self.builder.use_var(self.vars.globals);
                let payload = self.builder.ins().load(types::I64, self.trusted, globals, offset);
                let kind = self.kind(KIND_INT);
                self.push(sp, payload, kind);
            }
            "STORE_SUBSCR" => {
                let (index, index_kind) = self.pop(sp);
                let (container, container_kind) = self.pop(sp - 1);
                let (value, value_kind) = self.pop(sp - 2);
                self.ensure_object(container_kind);
                self.ensure_int(value_kind);
                let ctx = self.builder.use_var(self.vars.ctx);
                let call = self.builder.ins().call(
                    self.store_subscr_func,
                    &[ctx, container, index, index_kind, value],
                );
                let tag = self.builder.inst_results(call)[0];
                let zero = self.builder.ins().iconst(types::I64, 0);
                let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
                self.bail_if(bad);
            }
            "BINARY_SUBSCR" => {
                let (index, index_kind) = self.pop(sp);
                let (container, container_kind) = self.pop(sp - 1);
                self.ensure_object(container_kind);
                self.ensure_int(index_kind);
                let scratch_offset = (self.total_locals() * 8) as i64;
                let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
                let ctx = self.builder.use_var(self.vars.ctx);
                let call = self.builder.ins().call(
                    self.subscr_func,
                    &[ctx, container, index, scratch],
                );
                let tag = self.builder.inst_results(call)[0];
                let zero = self.builder.ins().iconst(types::I64, 0);
                let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
                self.bail_if(bad);
                let value = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
                let kind = self.kind(KIND_INT);
                self.push(sp - 2, value, kind);
            }
            "STORE_ATTR" => {
                let name_index = instruction.oparg as usize;
                let (object, object_kind) = self.pop(sp);
                let (value, value_kind) = self.pop(sp - 1);
                self.ensure_object(object_kind);
                self.ensure_int(value_kind);
                let name = self.builder.ins().iconst(types::I64, name_index as i64);
                let ctx = self.builder.use_var(self.vars.ctx);
                let code = self.builder.use_var(self.vars.code);
                let call = self.builder.ins().call(
                    self.store_func,
                    &[ctx, code, object, name, value],
                );
                let tag = self.builder.inst_results(call)[0];
                let zero = self.builder.ins().iconst(types::I64, 0);
                let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
                self.bail_if(bad);
            }
            "LOAD_ATTR" => {
                if instruction.oparg & 1 != 0 {
                    // 方法形态：只接 Plan 里配置好的精确 int bit_length/bit_count。
                    if self
                        .plan
                        .method_calls
                        .iter()
                        .any(|(load, _, _)| *load == instruction.offset)
                        || self
                            .plan
                            .general_method_calls
                            .iter()
                            .any(|(load, _, _, _)| *load == instruction.offset)
                    {
                        let null_payload = self.builder.ins().iconst(types::I64, 0);
                        let null_kind = self.kind(KIND_NULL);
                        self.push(sp, null_payload, null_kind);
                        return Ok(());
                    }
                    return Err(BlockReason::UnsupportedInstruction);
                }
                let name_index = (instruction.oparg >> 1) as usize;
                let (object, kind) = self.pop(sp);
                self.ensure_object(kind);
                let name = self.builder.ins().iconst(types::I64, name_index as i64);
                let scratch_offset = (self.total_locals() * 8) as i64;
                let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
                let ctx = self.builder.use_var(self.vars.ctx);
                let code = self.builder.use_var(self.vars.code);
                let call = self.builder.ins().call(
                    self.attr_func,
                    &[ctx, code, object, name, scratch],
                );
                let tag = self.builder.inst_results(call)[0];
                let zero = self.builder.ins().iconst(types::I64, 0);
                let bad = self.builder.ins().icmp(IntCC::Equal, tag, zero);
                self.bail_if(bad);
                let value = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
                let kind = self.kind(KIND_INT);
                self.push(sp - 1, value, kind);
            }
            "LOAD_CONST" => {
                let index = instruction.oparg as usize;
                let value = *self.plan.constants.get(&index).ok_or(BlockReason::NonIntegerConst)?;
                let payload = self.builder.ins().iconst(types::I64, value);
                let kind = self.kind(KIND_INT);
                self.push(sp, payload, kind);
            }
            "LOAD_FAST" | "LOAD_FAST_BORROW" => {
                self.load_local(sp, instruction.oparg as usize);
            }
            "LOAD_FAST_LOAD_FAST" | "LOAD_FAST_BORROW_LOAD_FAST_BORROW" => {
                // 高 4 位先压，低 4 位后压（解释器同口径）。
                let high = (instruction.oparg >> 4) as usize;
                let low = (instruction.oparg & 0x0F) as usize;
                self.load_local(sp, high);
                self.load_local(sp + 1, low);
            }
            "STORE_FAST" => {
                self.store_local(sp, instruction.oparg as usize);
            }
            "STORE_FAST_LOAD_FAST" => {
                // 高 4 位收 TOS，低 4 位再压回来（净 0）。
                let store = (instruction.oparg >> 4) as usize;
                let load = (instruction.oparg & 0x0F) as usize;
                self.store_local(sp, store);
                self.load_local(sp - 1, load);
            }
            "STORE_FAST_STORE_FAST" => {
                // 高 4 位收 TOS，低 4 位收 TOS1（净 −2）。
                let high = (instruction.oparg >> 4) as usize;
                let low = (instruction.oparg & 0x0F) as usize;
                self.store_local(sp, high);
                self.store_local(sp - 1, low);
            }
            "BINARY_OP" => {
                let index = instruction.oparg as usize;
                let (binary, _) = get_nb_ops().get(index).ok_or(BlockReason::Malformed)?;
                let (right, right_kind) = self.pop(sp);
                let (left, left_kind) = self.pop(sp - 1);
                if self.plan.object_mul_tails.contains(&instruction.offset) {
                    // 尾部 `a*b; return`：helper 1=新对象、0=int/不支持。
                    let scratch_offset = (self.total_locals() * 8 + 32) as i64;
                    let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
                    let ctx = self.builder.use_var(self.vars.ctx);
                    let id = self.builder.ins().iconst(types::I64, 23);
                    let zero = self.builder.ins().iconst(types::I64, 0);
                    let call = self.builder.ins().call(
                        self.intrinsic_func,
                        &[ctx, id, left, left_kind, right, right_kind, zero, zero, scratch],
                    );
                    let tag = self.builder.inst_results(call)[0];
                    let is_object = self.builder.ins().icmp(IntCC::NotEqual, tag, zero);
                    let object_block = self.builder.create_block();
                    let int_block = self.builder.create_block();
                    let cont = self.builder.create_block();
                    self.builder
                        .ins()
                        .brif(is_object, object_block, &[], int_block, &[]);
                    self.builder.switch_to_block(object_block);
                    let pointer = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
                    let out = self.builder.use_var(self.vars.out);
                    self.builder.ins().store(self.trusted, pointer, out, 0);
                    let tag = self.builder.ins().iconst(types::I64, TAG_OBJECT as i64);
                    self.builder.ins().return_(&[tag]);
                    self.builder.switch_to_block(int_block);
                    let (result, overflow) = self.builder.ins().smul_overflow(left, right);
                    self.guard_overflow(overflow);
                    let int_kind = self.kind(KIND_INT);
                    self.push(sp - 2, result, int_kind);
                    self.builder.ins().jump(cont, &[]);
                    self.builder.switch_to_block(cont);
                    return Ok(());
                }
                if self.plan.object_add_tails.contains(&instruction.offset) {
                    // 尾部 `a+b; return`：helper 返回 1=新对象、0=int/不支持。
                    let scratch_offset = (self.total_locals() * 8 + 24) as i64;
                    let scratch = self.builder.ins().iadd_imm_s(self.locals_ptr, scratch_offset);
                    let ctx = self.builder.use_var(self.vars.ctx);
                    let id = self.builder.ins().iconst(types::I64, 22);
                    let zero = self.builder.ins().iconst(types::I64, 0);
                    let call = self.builder.ins().call(
                        self.intrinsic_func,
                        &[ctx, id, left, left_kind, right, right_kind, zero, zero, scratch],
                    );
                    let tag = self.builder.inst_results(call)[0];
                    let is_object = self.builder.ins().icmp(IntCC::NotEqual, tag, zero);
                    let object_block = self.builder.create_block();
                    let int_block = self.builder.create_block();
                    let cont = self.builder.create_block();
                    self.builder
                        .ins()
                        .brif(is_object, object_block, &[], int_block, &[]);
                    self.builder.switch_to_block(object_block);
                    let pointer = self.builder.ins().load(types::I64, self.trusted, scratch, 0);
                    let out = self.builder.use_var(self.vars.out);
                    self.builder.ins().store(self.trusted, pointer, out, 0);
                    let tag = self.builder.ins().iconst(types::I64, TAG_OBJECT as i64);
                    self.builder.ins().return_(&[tag]);
                    self.builder.switch_to_block(int_block);
                    let (result, overflow) = self.builder.ins().sadd_overflow(left, right);
                    self.guard_overflow(overflow);
                    let int_kind = self.kind(KIND_INT);
                    self.push(sp - 2, result, int_kind);
                    self.builder.ins().jump(cont, &[]);
                    self.builder.switch_to_block(cont);
                    return Ok(());
                }
                if matches!(*binary, "NB_SUBSCR") {
                    let iter = self.plan.iter_subscripts.contains(&instruction.offset);
                    self.emit_subscr(left, left_kind, right, right_kind, sp, iter)?;
                    return Ok(());
                }
                self.ensure_intlike(left_kind);
                self.ensure_intlike(right_kind);
                let result = match *binary {
                    "NB_ADD" | "NB_INPLACE_ADD" => {
                        let (result, overflow) = self.builder.ins().sadd_overflow(left, right);
                        self.guard_overflow(overflow);
                        result
                    }
                    "NB_SUBTRACT" | "NB_INPLACE_SUBTRACT" => {
                        let (result, overflow) = self.builder.ins().ssub_overflow(left, right);
                        self.guard_overflow(overflow);
                        result
                    }
                    "NB_MULTIPLY" | "NB_INPLACE_MULTIPLY" => {
                        let (result, overflow) = self.builder.ins().smul_overflow(left, right);
                        self.guard_overflow(overflow);
                        result
                    }
                    "NB_FLOOR_DIVIDE" | "NB_INPLACE_FLOOR_DIVIDE" => self.emit_divmod(left, right, true),
                    "NB_REMAINDER" | "NB_INPLACE_REMAINDER" => self.emit_divmod(left, right, false),
                    "NB_AND" | "NB_INPLACE_AND" => self.builder.ins().band(left, right),
                    "NB_OR" | "NB_INPLACE_OR" => self.builder.ins().bor(left, right),
                    "NB_XOR" | "NB_INPLACE_XOR" => self.builder.ins().bxor(left, right),
                    "NB_LSHIFT" | "NB_INPLACE_LSHIFT" => self.emit_shift(left, right, true),
                    "NB_RSHIFT" | "NB_INPLACE_RSHIFT" => self.emit_shift(left, right, false),
                    _ => return Err(BlockReason::UnsupportedInstruction),
                };
                let kind = self.kind(KIND_INT);
                self.push(sp - 2, result, kind);
            }
            "COMPARE_OP" => {
                let index = (instruction.oparg >> 5) as usize;
                let operator = *get_cmp_op().get(index).ok_or(BlockReason::Malformed)?;
                let id = match operator {
                    "==" => 16,
                    "!=" => 17,
                    "<" => 18,
                    "<=" => 19,
                    ">" => 20,
                    ">=" => 21,
                    _ => return Err(BlockReason::Malformed),
                };
                let (right, right_kind) = self.pop(sp);
                let (left, left_kind) = self.pop(sp - 1);
                self.emit_compare_intrinsic(id, left, left_kind, right, right_kind, sp)?;
            }
            "UNARY_NEGATIVE" => {
                let (payload, kind) = self.pop(sp);
                self.ensure_intlike(kind);
                let zero = self.builder.ins().iconst(types::I64, 0);
                let (result, overflow) = self.builder.ins().ssub_overflow(zero, payload);
                self.guard_overflow(overflow);
                let kind = self.kind(KIND_INT);
                self.push(sp - 1, result, kind);
            }
            "UNARY_INVERT" => {
                let (payload, kind) = self.pop(sp);
                self.ensure_intlike(kind);
                let result = self.builder.ins().bnot(payload);
                let kind = self.kind(KIND_INT);
                self.push(sp - 1, result, kind);
            }
            "TO_BOOL" | "UNARY_NOT" => {
                let (payload, kind) = self.pop(sp);
                self.ensure_intlike(kind);
                let zero = self.builder.ins().iconst(types::I64, 0);
                let condition = if name == "UNARY_NOT" {
                    IntCC::Equal
                } else {
                    IntCC::NotEqual
                };
                let truth = self.builder.ins().icmp(condition, payload, zero);
                let payload = self.builder.ins().uextend(types::I64, truth);
                let kind = self.kind(KIND_BOOL);
                self.push(sp - 1, payload, kind);
            }
            "COPY" => {
                let n = instruction.oparg as usize;
                if n == 0 || n > sp {
                    return Err(BlockReason::Malformed);
                }
                let source = sp - n;
                let payload = self.builder.use_var(self.vars.stack_payload[source]);
                let kind = self.builder.use_var(self.vars.stack_kind[source]);
                self.push(sp, payload, kind);
            }
            "SWAP" => {
                let n = instruction.oparg as usize;
                if n == 0 || n > sp {
                    return Err(BlockReason::Malformed);
                }
                let source = sp - n;
                let top = sp - 1;
                if source != top {
                    let top_payload = self.builder.use_var(self.vars.stack_payload[top]);
                    let top_kind = self.builder.use_var(self.vars.stack_kind[top]);
                    let src_payload = self.builder.use_var(self.vars.stack_payload[source]);
                    let src_kind = self.builder.use_var(self.vars.stack_kind[source]);
                    self.push(top, src_payload, src_kind);
                    self.push(source, top_payload, top_kind);
                }
            }
            "POP_TOP" => {
                self.pop(sp);
            }
            _ => return Err(BlockReason::UnsupportedInstruction),
        }
        Ok(())
    }

}
