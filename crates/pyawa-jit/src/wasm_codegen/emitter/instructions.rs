// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

impl<'a> Emitter<'a> {
    // ---- simple ops --------------------------------------------------------

    pub(super) fn emit_simple(
        &mut self,
        instruction: &Instruction,
        sp: usize,
        name: &str,
    ) -> Result<(), BlockReason> {
        match name {
            "COPY" => {
                let n = instruction.oparg as usize;
                if n == 0 || n > sp {
                    return Err(BlockReason::Malformed);
                }
                let source = sp - n;
                self.local_get(self.sloc(source));
                self.local_set(self.sloc(sp));
                self.local_get(self.tloc(source));
                self.local_set(self.tloc(sp));
            }
            "SWAP" => {
                let n = instruction.oparg as usize;
                if n == 0 || n > sp {
                    return Err(BlockReason::Malformed);
                }
                let source = sp - n;
                let top = sp - 1;
                if source != top {
                    self.local_get(self.sloc(top));
                    self.local_get(self.sloc(source));
                    self.local_set(self.sloc(top));
                    self.local_set(self.sloc(source));
                    self.local_get(self.tloc(top));
                    self.local_get(self.tloc(source));
                    self.local_set(self.tloc(top));
                    self.local_set(self.tloc(source));
                }
            }
            "RESUME" | "NOP" | "NOT_TAKEN" | "POP_TOP" => {}
            "PUSH_NULL" => {
                self.i64_const(0);
                self.local_set(self.sloc(sp));
                self.i32_const(KIND_NULL);
                self.local_set(self.tloc(sp));
            }
            "LOAD_SMALL_INT" => {
                self.i64_const(i64::from(instruction.oparg));
                self.local_set(self.sloc(sp));
                self.i32_const(KIND_INT);
                self.local_set(self.tloc(sp));
            }
            "LOAD_GLOBAL" => {
                if let Some(intrinsic) = self.intrinsics.get(&instruction.offset) {
                    self.i64_const(i64::from(*intrinsic));
                    self.local_set(self.sloc(sp));
                    self.i32_const(KIND_INTRINSIC);
                    self.local_set(self.tloc(sp));
                    self.i64_const(0);
                    self.local_set(self.sloc(sp + 1));
                    self.i32_const(KIND_NULL);
                    self.local_set(self.tloc(sp + 1));
                    return Ok(());
                }
                let name_index = (instruction.oparg >> 1) as usize;
                if instruction.oparg & 1 != 0 {
                    let Some((_, pointer)) = self
                        .plan
                        .builtin_callables
                        .iter()
                        .find(|(index, _)| *index == name_index)
                    else {
                        // 不是内建：可能是普通对象全局（用户函数），下面再判断。
                        if self
                            .plan
                            .object_globals
                            .iter()
                            .any(|index| *index == name_index)
                        {
                            let slot = crate::analysis::global_slot(self.plan, name_index)
                                .ok_or(BlockReason::Malformed)?;
                            self.local_get(3);
                            self.i32_const((slot * 8) as i32);
                            self.i32_add();
                            self.i64_load();
                            self.local_set(self.sloc(sp));
                            self.i32_const(KIND_OBJECT);
                            self.local_set(self.tloc(sp));
                            self.i64_const(0);
                            self.local_set(self.sloc(sp + 1));
                            self.i32_const(KIND_NULL);
                            self.local_set(self.tloc(sp + 1));
                            return Ok(());
                        }
                        return Err(BlockReason::UnsupportedInstruction);
                    };
                    self.i64_const(*pointer as i64);
                    self.local_set(self.sloc(sp));
                    self.i32_const(KIND_OBJECT);
                    self.local_set(self.tloc(sp));
                    self.i64_const(0);
                    self.local_set(self.sloc(sp + 1));
                    self.i32_const(KIND_NULL);
                    self.local_set(self.tloc(sp + 1));
                    return Ok(());
                }
                if instruction.oparg & 1 != 0 {
                    let Some(_) = self
                        .plan
                        .object_globals
                        .iter()
                        .find(|index| **index == name_index)
                    else {
                        return Err(BlockReason::UnsupportedInstruction);
                    };
                    let slot = crate::analysis::global_slot(self.plan, name_index)
                        .ok_or(BlockReason::Malformed)?;
                    self.local_get(3);
                    self.i32_const((slot * 8) as i32);
                    self.i32_add();
                    self.i64_load();
                    self.local_set(self.sloc(sp));
                    self.i32_const(KIND_OBJECT);
                    self.local_set(self.tloc(sp));
                    self.i64_const(0);
                    self.local_set(self.sloc(sp + 1));
                    self.i32_const(KIND_NULL);
                    self.local_set(self.tloc(sp + 1));
                    return Ok(());
                }
                let slot = crate::analysis::global_slot(self.plan, name_index)
                    .ok_or(BlockReason::Malformed)?;
                self.local_get(3);
                self.i32_const((slot * 8) as i32);
                self.i32_add();
                self.i64_load();
                self.local_set(self.sloc(sp));
                self.i32_const(KIND_INT);
                self.local_set(self.tloc(sp));
            }
            "STORE_ATTR" => {
                let object_slot = sp - 1;
                let value_slot = sp - 2;
                self.ensure_object(object_slot);
                self.ensure_int(value_slot);
                self.local_get(4); // state
                self.local_get(5); // code
                self.local_get(self.sloc(object_slot));
                self.i64_const(instruction.oparg as i64);
                self.local_get(self.sloc(value_slot));
                self.call(1);
                self.i32_eqz();
                self.if_empty();
                self.return_zero();
                self.end();
            }
            "LOAD_ATTR" => {
                if instruction.oparg & 1 != 0 {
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
                        self.i64_const(0);
                        self.local_set(self.sloc(sp));
                        self.i32_const(KIND_NULL);
                        self.local_set(self.tloc(sp));
                        return Ok(());
                    }
                    return Err(BlockReason::UnsupportedInstruction);
                }
                let slot = sp - 1;
                self.ensure_object(slot);
                self.local_get(4); // state
                self.local_get(5); // code
                self.local_get(self.sloc(slot));
                self.i64_const((instruction.oparg >> 1) as i64);
                self.local_get(0); // locals_ptr
                self.i32_const((self.nlocals * 8) as i32);
                self.i32_add();
                self.call(0);
                self.i32_eqz();
                self.if_empty();
                self.return_zero();
                self.end();
                self.local_get(0);
                self.i32_const((self.nlocals * 8) as i32);
                self.i32_add();
                self.i64_load();
                self.local_set(self.sloc(slot));
                self.i32_const(KIND_INT);
                self.local_set(self.tloc(slot));
            }
            "LOAD_CONST" => {
                let value = *self
                    .plan
                    .constants
                    .get(&(instruction.oparg as usize))
                    .ok_or(BlockReason::NonIntegerConst)?;
                self.i64_const(value);
                self.local_set(self.sloc(sp));
                self.i32_const(KIND_INT);
                self.local_set(self.tloc(sp));
            }
            "LOAD_FAST" | "LOAD_FAST_BORROW" => {
                self.emit_load_local(instruction.oparg as usize, sp);
            }
            "LOAD_FAST_LOAD_FAST" | "LOAD_FAST_BORROW_LOAD_FAST_BORROW" => {
                let high = (instruction.oparg >> 4) as usize;
                let low = (instruction.oparg & 0x0f) as usize;
                self.emit_load_local(high, sp);
                self.emit_load_local(low, sp + 1);
            }
            "STORE_FAST" => {
                self.emit_store_local(instruction.oparg as usize, sp - 1);
            }
            "STORE_FAST_LOAD_FAST" => {
                let store = (instruction.oparg >> 4) as usize;
                let load = (instruction.oparg & 0x0f) as usize;
                self.emit_store_local(store, sp - 1);
                self.emit_load_local(load, sp - 1);
            }
            "STORE_FAST_STORE_FAST" => {
                let high = (instruction.oparg >> 4) as usize;
                let low = (instruction.oparg & 0x0f) as usize;
                self.emit_store_local(high, sp - 1);
                self.emit_store_local(low, sp - 2);
            }
            "STORE_SUBSCR" => {
                let index_slot = sp - 1;
                let container_slot = sp - 2;
                let value_slot = sp - 3;
                self.ensure_object(container_slot);
                self.ensure_int(value_slot);
                self.local_get(4); // state
                self.local_get(self.sloc(container_slot));
                self.local_get(self.sloc(index_slot));
                self.local_get(self.tloc(index_slot));
                self.local_get(self.sloc(value_slot));
                self.call(4);
                self.i32_eqz();
                self.if_empty();
                self.return_zero();
                self.end();
            }
            "BINARY_OP" => {
                let index = instruction.oparg as usize;
                let (binary, _) = get_nb_ops().get(index).ok_or(BlockReason::Malformed)?;
                let left = sp - 2;
                let right = sp - 1;
                if self.plan.object_mul_tails.contains(&instruction.offset) {
                    let scratch = ((self.nlocals + 8) * 8) as i32;
                    self.local_get(4);
                    self.i64_const(23);
                    self.local_get(self.sloc(left));
                    self.local_get(self.tloc(left));
                    self.local_get(self.sloc(right));
                    self.local_get(self.tloc(right));
                    self.i64_const(0);
                    self.i32_const(0);
                    self.local_get(0);
                    self.i32_const(scratch);
                    self.i32_add();
                    self.call(5);
                    self.i32_eqz();
                    self.if_empty();
                    self.ensure_intlike(left);
                    self.ensure_intlike(right);
                    self.emit_mul(left, right);
                    self.else_empty();
                    self.local_get(2); // out
                    self.local_get(0);
                    self.i32_const(scratch);
                    self.i32_add();
                    self.i64_load();
                    self.i64_store();
                    self.i32_const(3);
                    self.push(WasmInstruction::Return);
                    self.end();
                    return Ok(());
                }
                if self.plan.object_add_tails.contains(&instruction.offset) {
                    let scratch = ((self.nlocals + 6) * 8) as i32;
                    self.local_get(4); // state
                    self.i64_const(22);
                    self.local_get(self.sloc(left));
                    self.local_get(self.tloc(left));
                    self.local_get(self.sloc(right));
                    self.local_get(self.tloc(right));
                    self.i64_const(0);
                    self.i32_const(0);
                    self.local_get(0);
                    self.i32_const(scratch);
                    self.i32_add();
                    self.call(5);
                    self.i32_eqz();
                    self.if_empty();
                    self.ensure_intlike(left);
                    self.ensure_intlike(right);
                    self.emit_add(left, right);
                    self.else_empty();
                    self.local_get(2); // out（store 的地址在前）
                    self.local_get(0);
                    self.i32_const(scratch);
                    self.i32_add();
                    self.i64_load();
                    self.i64_store();
                    self.i32_const(3); // TAG_OBJECT
                    self.push(WasmInstruction::Return);
                    self.end();
                    return Ok(());
                }
                if matches!(*binary, "NB_SUBSCR") {
                    let iter = self.plan.iter_subscripts.contains(&instruction.offset);
                    self.emit_subscr(left, right, iter);
                } else {
                    self.ensure_intlike(left);
                    self.ensure_intlike(right);
                    match *binary {
                    "NB_ADD" | "NB_INPLACE_ADD" => self.emit_add(left, right),
                    "NB_SUBTRACT" | "NB_INPLACE_SUBTRACT" => self.emit_sub(left, right),
                    "NB_MULTIPLY" | "NB_INPLACE_MULTIPLY" => self.emit_mul(left, right),
                    "NB_FLOOR_DIVIDE" | "NB_INPLACE_FLOOR_DIVIDE" => {
                        self.emit_divmod(left, right, true);
                    }
                    "NB_REMAINDER" | "NB_INPLACE_REMAINDER" => {
                        self.emit_divmod(left, right, false);
                    }
                    "NB_AND" | "NB_INPLACE_AND" => self.emit_bitwise(left, right, 0x83),
                    "NB_OR" | "NB_INPLACE_OR" => self.emit_bitwise(left, right, 0x84),
                    "NB_XOR" | "NB_INPLACE_XOR" => self.emit_bitwise(left, right, 0x85),
                    "NB_LSHIFT" | "NB_INPLACE_LSHIFT" => self.emit_shift(left, right, true),
                    "NB_RSHIFT" | "NB_INPLACE_RSHIFT" => self.emit_shift(left, right, false),
                    _ => return Err(BlockReason::UnsupportedInstruction),
                    }
                }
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
                let left = sp - 2;
                let right = sp - 1;
                self.local_get(4); // state
                self.i64_const(i64::from(id));
                self.local_get(self.sloc(left));
                self.local_get(self.tloc(left));
                self.local_get(self.sloc(right));
                self.local_get(self.tloc(right));
                self.i64_const(0);
                self.i32_const(0);
                self.local_get(0);
                self.i32_const(((self.nlocals + 4) * 8) as i32);
                self.i32_add();
                self.call(5);
                self.i32_eqz();
                self.if_empty();
                self.return_zero();
                self.end();
                self.local_get(0);
                self.i32_const(((self.nlocals + 4) * 8) as i32);
                self.i32_add();
                self.i64_load();
                self.local_set(self.sloc(left));
                self.i32_const(KIND_BOOL);
                self.local_set(self.tloc(left));
            }
            "UNARY_NEGATIVE" => {
                let slot = sp - 1;
                self.ensure_intlike(slot);
                self.local_get(self.sloc(slot));
                self.i64_const(i64::MIN);
                self.i64_eq();
                self.if_empty();
                self.return_zero();
                self.end();
                self.i64_const(0);
                self.local_get(self.sloc(slot));
                self.i64_sub();
                self.local_set(self.sloc(slot));
                self.i32_const(KIND_INT);
                self.local_set(self.tloc(slot));
            }
            "UNARY_INVERT" => {
                let slot = sp - 1;
                self.ensure_intlike(slot);
                self.local_get(self.sloc(slot));
                self.i64_const(-1);
                self.i64_xor();
                self.local_set(self.sloc(slot));
                self.i32_const(KIND_INT);
                self.local_set(self.tloc(slot));
            }
            "TO_BOOL" | "UNARY_NOT" => {
                let slot = sp - 1;
                self.ensure_intlike(slot);
                self.local_get(self.sloc(slot));
                self.i64_const(0);
                if name == "UNARY_NOT" {
                    self.i64_eq();
                } else {
                    self.i64_ne();
                }
                self.i64_extend_i32_u();
                self.local_set(self.sloc(slot));
                self.i32_const(KIND_BOOL);
                self.local_set(self.tloc(slot));
            }
            _ => return Err(BlockReason::UnsupportedInstruction),
        }
        Ok(())
    }

    /// 纯内建 len/abs：调 import 5，结果压回 callable 槽。
    pub(super) fn emit_intrinsic(&mut self, intrinsic: u8, sp: usize) {
        let arity = crate::predicate::intrinsic_arity(intrinsic);
        let (first, result_slot) = if arity == 0 {
            (sp - 2, sp - 2)
        } else {
            (sp - arity, sp - arity - 2)
        };
        let offset = ((self.nlocals + 1) * 8) as i32;
        self.local_get(4); // state
        self.i64_const(i64::from(intrinsic));
        self.local_get(self.sloc(first));
        self.local_get(self.tloc(first));
        if arity == 2 {
            self.local_get(self.sloc(first + 1));
            self.local_get(self.tloc(first + 1));
            self.i64_const(0);
            self.i32_const(0);
        } else if arity == 3 {
            self.local_get(self.sloc(first + 1));
            self.local_get(self.tloc(first + 1));
            self.local_get(self.sloc(first + 2));
            self.local_get(self.tloc(first + 2));
        } else {
            self.i64_const(0);
            self.i32_const(0);
            self.i64_const(0);
            self.i32_const(0);
        }
        self.local_get(0);
        self.i32_const(offset);
        self.i32_add();
        self.call(5);
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(0);
        self.i32_const(offset);
        self.i32_add();
        self.i64_load();
        self.local_set(self.sloc(result_slot));
        self.i32_const(if crate::predicate::intrinsic_result_is_bool(intrinsic) {
            KIND_BOOL
        } else {
            KIND_INT
        });
        self.local_set(self.tloc(result_slot));
    }

    /// 尾调用：copy callable/args 到影子数组尾部，调 `pyawa_wasm_jit_call_tail`，直接 return。
    pub(super) fn emit_mul_len_tail(&mut self, sp: usize) -> Result<(), BlockReason> {
        let left = sp - 2;
        let right = sp - 1;
        let scratch = ((self.nlocals + 12) * 8) as i32;
        self.local_get(4);
        self.i64_const(25);
        self.local_get(self.sloc(left));
        self.local_get(self.tloc(left));
        self.local_get(self.sloc(right));
        self.local_get(self.tloc(right));
        self.i64_const(0);
        self.i32_const(0);
        self.local_get(0);
        self.i32_const(scratch);
        self.i32_add();
        self.call(5);
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(2);
        self.local_get(0);
        self.i32_const(scratch);
        self.i32_add();
        self.i64_load();
        self.i64_store();
        self.i32_const(1);
        self.push(WasmInstruction::Return);
        return Ok(());
    }

    pub(super) fn emit_method_len_tail(
        &mut self,
        sp: usize,
        name_index: usize,
    ) -> Result<(), BlockReason> {
        let object = sp - 1;
        self.local_get(4); // state
        self.local_get(5); // code
        self.local_get(self.sloc(object));
        self.local_get(self.tloc(object));
        self.i64_const(name_index as i64);
        self.local_get(2); // out
        self.call(8);
        self.local_set(self.tloc(sp - 1));
        self.local_get(self.tloc(sp - 1));
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tloc(sp - 1));
        self.i32_const(4);
        self.i32_eq();
        self.if_empty();
        self.local_get(self.tloc(sp - 1));
        self.push(WasmInstruction::Return);
        self.end();
        self.i32_const(1);
        self.push(WasmInstruction::Return);
        Ok(())
    }

    pub(super) fn emit_add_len_tail(&mut self, sp: usize) -> Result<(), BlockReason> {
        let left = sp - 2;
        let right = sp - 1;
        let scratch = ((self.nlocals + 10) * 8) as i32;
        self.local_get(4);
        self.i64_const(24);
        self.local_get(self.sloc(left));
        self.local_get(self.tloc(left));
        self.local_get(self.sloc(right));
        self.local_get(self.tloc(right));
        self.i64_const(0);
        self.i32_const(0);
        self.local_get(0);
        self.i32_const(scratch);
        self.i32_add();
        self.call(5);
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(2); // out
        self.local_get(0);
        self.i32_const(scratch);
        self.i32_add();
        self.i64_load();
        self.i64_store();
        self.i32_const(1); // TAG_INT
        self.push(WasmInstruction::Return);
        return Ok(());
    }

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
        let base = self.nlocals + 1;
        for argument in 0..nargs {
            let slot = sp - nargs + argument;
            let offset = ((base + argument) * 8) as i32;
            self.local_get(0);
            self.i32_const(offset);
            self.i32_add();
            self.local_get(self.sloc(slot));
            self.i64_store();
            self.local_get(1);
            self.i32_const((base + argument) as i32);
            self.i32_add();
            self.local_get(self.tloc(slot));
            self.i32_store8();
        }
        self.local_get(4); // state
        self.local_get(5); // code
        self.local_get(self.sloc(object_slot));
        self.local_get(self.tloc(object_slot));
        self.i64_const(name_index as i64);
        self.local_get(0);
        self.i32_const((base * 8) as i32);
        self.i32_add();
        self.local_get(1);
        self.i32_const(base as i32);
        self.i32_add();
        self.i32_const(nargs as i32);
        if discard {
            self.i32_const(0);
        } else {
            self.local_get(2);
        }
        self.call(7);
        if !discard {
            self.push(WasmInstruction::Return);
            return Ok(());
        }
        self.local_set(self.tloc(sp - 1));
        self.local_get(self.tloc(sp - 1));
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tloc(sp - 1));
        self.i32_const(4);
        self.i32_eq();
        self.if_empty();
        self.local_get(self.tloc(sp - 1));
        self.push(WasmInstruction::Return);
        self.end();
        Ok(())
    }

    pub(super) fn emit_value_call(&mut self, instruction: &Instruction, sp: usize) -> Result<(), BlockReason> {
        let nargs = instruction.oparg as usize;
        if nargs > CALL_SCRATCH {
            return Err(BlockReason::UnsupportedInstruction);
        }
        let callable = sp.checked_sub(nargs + 2).ok_or(BlockReason::Malformed)?;
        let base = self.nlocals + 1;
        for argument in 0..nargs {
            let slot = sp - nargs + argument;
            let offset = ((base + argument) * 8) as i32;
            self.local_get(0);
            self.i32_const(offset);
            self.i32_add();
            self.local_get(self.sloc(slot));
            self.i64_store();
            self.local_get(1);
            self.i32_const((base + argument) as i32);
            self.i32_add();
            self.local_get(self.tloc(slot));
            self.i32_store8();
        }
        self.local_get(4);
        self.local_get(5);
        self.local_get(self.sloc(callable));
        self.local_get(self.tloc(callable));
        self.local_get(0);
        self.i32_const((base * 8) as i32);
        self.i32_add();
        self.local_get(1);
        self.i32_const(base as i32);
        self.i32_add();
        self.i32_const(nargs as i32);
        self.local_get(2);
        self.call(9);
        self.local_set(self.tloc(sp - 1));
        self.local_get(self.tloc(sp - 1));
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tloc(sp - 1));
        self.i32_const(4);
        self.i32_eq();
        self.if_empty();
        self.local_get(self.tloc(sp - 1));
        self.push(WasmInstruction::Return);
        self.end();
        self.local_get(self.tloc(sp - 1));
        self.i32_const(3);
        self.i32_eq();
        self.if_empty();
        self.i32_const(3);
        self.local_set(self.tloc(callable));
        self.else_empty();
        self.local_get(self.tloc(sp - 1));
        self.i32_const(1);
        self.push(WasmInstruction::I32Sub);
        self.local_set(self.tloc(callable));
        self.end();
        self.local_get(2);
        self.i64_load();
        self.local_set(self.sloc(callable));
        Ok(())
    }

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
        let callable = sp
            .checked_sub(nargs + 2)
            .ok_or(BlockReason::Malformed)?;
        let base = self.nlocals + 1;
        for argument in 0..nargs {
            let slot = sp - nargs + argument;
            let offset = ((base + argument) * 8) as i32;
            self.local_get(0);
            self.i32_const(offset);
            self.i32_add();
            self.local_get(self.sloc(slot));
            self.i64_store();
            self.local_get(1);
            self.i32_const((base + argument) as i32);
            self.i32_add();
            self.local_get(self.tloc(slot));
            self.i32_store8();
        }
        self.local_get(4); // state
        self.local_get(5); // code
        self.local_get(self.sloc(callable));
        self.local_get(self.tloc(callable)); // i32 kind
        self.local_get(0);
        self.i32_const((base * 8) as i32);
        self.i32_add();
        self.local_get(1);
        self.i32_const(base as i32);
        self.i32_add();
        self.i32_const(nargs as i32);
        if discard {
            self.i32_const(0);
        } else {
            self.local_get(2); // out
        }
        self.call(2);
        if !discard {
            self.push(WasmInstruction::Return); // return tag
            return Ok(());
        }
        // 0 = 调用前不可接（无副作用）⇒ 回落；4 = 异常 ⇒ 返回标签；其余成功继续。
        self.local_set(self.tloc(sp - 1));
        self.local_get(self.tloc(sp - 1));
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tloc(sp - 1));
        self.i32_const(4);
        self.i32_eq();
        self.if_empty();
        self.local_get(self.tloc(sp - 1));
        self.push(WasmInstruction::Return);
        self.end();
        Ok(())
    }

}

