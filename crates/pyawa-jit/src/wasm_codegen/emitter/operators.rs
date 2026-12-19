// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

impl<'a> Emitter<'a> {
    /// `NB_SUBSCR`：只读精确 list/tuple 的精确 int 元素。
    pub(super) fn emit_subscr(&mut self, container: usize, index: usize, iter: bool) {
        self.ensure_object(container);
        self.local_get(4); // state
        self.local_get(self.sloc(container));
        self.local_get(self.sloc(index));
        self.local_get(self.tloc(index));
        self.local_get(0);
        self.i32_const((self.nlocals * 8) as i32);
        self.i32_add();
        self.call(if iter { 6 } else { 3 });
        self.local_set(self.tloc(container));
        self.local_get(self.tloc(container));
        self.i32_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(0);
        self.i32_const((self.nlocals * 8) as i32);
        self.i32_add();
        self.i64_load();
        self.local_set(self.sloc(container));
        if iter {
            // 1 = int，2 = 对象（借用指针）。
            self.local_get(self.tloc(container));
            self.i32_const(1);
            self.i32_eq();
            self.if_empty();
            self.i32_const(KIND_INT);
            self.local_set(self.tloc(container));
            self.else_empty();
            self.i32_const(KIND_OBJECT);
            self.local_set(self.tloc(container));
            self.end();
        } else {
            self.i32_const(KIND_INT);
            self.local_set(self.tloc(container));
        }
    }

    pub(super) fn emit_mul(&mut self, left: usize, right: usize) {
        self.local_get(self.sloc(left));
        self.local_set(self.tmp_a);
        self.local_get(self.sloc(right));
        self.local_set(self.tmp_b);
        // a == 0 ⇒ 0；否则检查 a == -1 && b == MIN（除法会 trap），再算并验证 c / a == b。
        self.local_get(self.tmp_a);
        self.i64_eqz();
        self.if_empty();
        self.i64_const(0);
        self.local_set(self.tmp_c);
        self.else_empty();
        self.local_get(self.tmp_a);
        self.i64_const(-1);
        self.i64_eq();
        self.if_empty();
        self.local_get(self.tmp_b);
        self.i64_const(i64::MIN);
        self.i64_eq();
        self.if_empty();
        self.return_zero();
        self.end();
        self.end();
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_b);
        self.i64_mul();
        self.local_set(self.tmp_c);
        self.local_get(self.tmp_c);
        self.local_get(self.tmp_a);
        self.i64_div_s();
        self.local_get(self.tmp_b);
        self.i64_ne();
        self.if_empty();
        self.return_zero();
        self.end();
        self.end();
        self.local_get(self.tmp_c);
        self.local_set(self.sloc(left));
        self.i32_const(KIND_INT);
        self.local_set(self.tloc(left));
    }

    pub(super) fn emit_divmod(&mut self, left: usize, right: usize, want_quotient: bool) {
        self.local_get(self.sloc(left));
        self.local_set(self.tmp_a);
        self.local_get(self.sloc(right));
        self.local_set(self.tmp_b);
        // 除零 / `MIN / -1` 一律回落（让解释器抛 ZeroDivisionError / 算大整数）。
        self.local_get(self.tmp_b);
        self.i64_eqz();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tmp_a);
        self.i64_const(i64::MIN);
        self.i64_eq();
        self.if_empty();
        self.local_get(self.tmp_b);
        self.i64_const(-1);
        self.i64_eq();
        self.if_empty();
        self.return_zero();
        self.end();
        self.end();
        // q = a / b（截断），r = a % b；再按 Python 的向负无穷取整修正。
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_b);
        self.i64_div_s();
        self.local_set(self.tmp_c);
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_b);
        self.i64_rem_s();
        self.local_set(self.tmp_d);
        self.local_get(self.tmp_d);
        self.i64_eqz();
        self.if_empty();
        // r == 0：不修正。
        self.else_empty();
        self.local_get(self.tmp_d);
        self.i64_const(0);
        self.i64_lt_s();
        self.local_get(self.tmp_b);
        self.i64_const(0);
        self.i64_lt_s();
        self.i32_ne();
        self.if_empty();
        self.local_get(self.tmp_c);
        self.i64_const(1);
        self.i64_sub();
        self.local_set(self.tmp_c);
        self.local_get(self.tmp_d);
        self.local_get(self.tmp_b);
        self.i64_add();
        self.local_set(self.tmp_d);
        self.end();
        self.end();
        if want_quotient {
            self.local_get(self.tmp_c);
        } else {
            self.local_get(self.tmp_d);
        }
        self.local_set(self.sloc(left));
        self.i32_const(KIND_INT);
        self.local_set(self.tloc(left));
    }

    pub(super) fn emit_bitwise(&mut self, left: usize, right: usize, opcode: u8) {
        let instruction = match opcode {
            0x83 => WasmInstruction::I64And,
            0x84 => WasmInstruction::I64Or,
            0x85 => WasmInstruction::I64Xor,
            _ => {
                return;
            }
        };
        self.local_get(self.sloc(left));
        self.local_get(self.sloc(right));
        self.push(instruction);
        self.local_set(self.sloc(left));
        self.i32_const(KIND_INT);
        self.local_set(self.tloc(left));
    }

    pub(super) fn emit_shift(&mut self, left: usize, right: usize, is_left: bool) {
        self.local_get(self.sloc(right));
        self.local_set(self.tmp_b);
        // 移位量必须在 0..63；负数/超界一律回落（解释器处理 ValueError / 大整数）。
        self.local_get(self.tmp_b);
        self.i64_const(0);
        self.i64_lt_s();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tmp_b);
        self.i64_const(64);
        self.i64_ge_s();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.sloc(left));
        self.local_set(self.tmp_a);
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_b);
        if is_left {
            self.i64_shl();
        } else {
            self.i64_shr_s();
        }
        self.local_set(self.tmp_c);
        if is_left {
            // 左移必须能移回去，否则溢出回落。
            self.local_get(self.tmp_c);
            self.local_get(self.tmp_b);
            self.i64_shr_s();
            self.local_get(self.tmp_a);
            self.i64_ne();
            self.if_empty();
            self.return_zero();
            self.end();
        }
        self.local_get(self.tmp_c);
        self.local_set(self.sloc(left));
        self.i32_const(KIND_INT);
        self.local_set(self.tloc(left));
    }

    pub(super) fn emit_load_local(&mut self, slot: usize, sp: usize) {
        self.local_get(self.kloc(slot));
        self.i32_const(KIND_UNBOUND);
        self.i32_eq();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.iloc(slot));
        self.local_set(self.sloc(sp));
        self.local_get(self.kloc(slot));
        self.local_set(self.tloc(sp));
    }

    pub(super) fn emit_store_local(&mut self, slot: usize, from: usize) {
        self.local_get(self.sloc(from));
        self.local_set(self.iloc(slot));
        self.local_get(self.tloc(from));
        self.local_set(self.kloc(slot));
    }

    pub(super) fn emit_add(&mut self, left: usize, right: usize) {
        self.local_get(self.sloc(left));
        self.local_set(self.tmp_a);
        self.local_get(self.sloc(right));
        self.local_set(self.tmp_b);
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_b);
        self.i64_add();
        self.local_set(self.tmp_c);
        // (a ^ c) & (b ^ c) < 0 ⇒ 溢出
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_c);
        self.i64_xor();
        self.local_get(self.tmp_b);
        self.local_get(self.tmp_c);
        self.i64_xor();
        self.i64_and();
        self.i64_const(0);
        self.i64_lt_s();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tmp_c);
        self.local_set(self.sloc(left));
        self.i32_const(KIND_INT);
        self.local_set(self.tloc(left));
    }

    pub(super) fn emit_sub(&mut self, left: usize, right: usize) {
        self.local_get(self.sloc(left));
        self.local_set(self.tmp_a);
        self.local_get(self.sloc(right));
        self.local_set(self.tmp_b);
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_b);
        self.i64_sub();
        self.local_set(self.tmp_c);
        // (a ^ b) & (a ^ c) < 0 ⇒ 溢出
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_b);
        self.i64_xor();
        self.local_get(self.tmp_a);
        self.local_get(self.tmp_c);
        self.i64_xor();
        self.i64_and();
        self.i64_const(0);
        self.i64_lt_s();
        self.if_empty();
        self.return_zero();
        self.end();
        self.local_get(self.tmp_c);
        self.local_set(self.sloc(left));
        self.i32_const(KIND_INT);
        self.local_set(self.tloc(left));
    }
}

