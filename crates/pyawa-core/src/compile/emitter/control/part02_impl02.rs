// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Emitter {
    /// **`yield from`** 的公共发射（第 315 轮）：语句形态末尾补 `POP_TOP`（值丢掉）、表达式形态不补。
    /// 形状照参照实测：`<被委派的表达式>; GET_YIELD_FROM_ITER; [L1] LOAD_CONST None; SEND <L2>;
    /// YIELD_VALUE 1; RESUME 2; POP_TOP; JUMP_BACKWARD_NO_INTERRUPT <L1>; [L2] END_SEND`。
    /// 中间那条 `POP_TOP` 与 `async for` 同款（本层 `YIELD_VALUE`／`RESUME` 的语义与参照不同，
    /// 不收走恢复时送进来的值，下一轮就会把它当迭代器），**如实登记**。
    pub(crate) fn emit_yield_from(
        &mut self,
        value: &Expression,
        span: Span,
        discard: bool,
    ) -> Result<(), CompileError> {
        self.emit_expression(value)?;
        self.emit_named(span, "GET_YIELD_FROM_ITER", 0);
        let loop_label = self.new_label();
        let done = self.new_label();
        // **A-2a：与 CPython 3.14 同形状**（`...; LOAD_CONST None; L: SEND; YIELD_VALUE 1;
        // RESUME 2; JUMP_BACKWARD L; END_SEND` —— **循环标签在 `SEND` 上**、循环尾**没有**
        // `POP_TOP`）。旧形状把标签打在 `LOAD_CONST None` 前、循环尾多一条 `POP_TOP`：
        // 恢复时送进来的值被 POP_TOP 吃掉、下一轮又重压 `None` ⇒ `gen.send(x)` 的值到不了
        // 被委托的生成器（对照 python3 3.14.4 实测 ✗；A-2a 修）。
        let none_index = self.intern_constant(Constant::None);
        self.emit_indexed(span, "LOAD_CONST", none_index);
        self.mark_label(loop_label);
        self.emit_directed_jump(span, opcode::opcode("SEND").expect("SEND 在表里"), done, false);
        self.emit_named(span, "YIELD_VALUE", 1);
        self.emit_named(span, "RESUME", 2);
        self.emit_directed_jump(
            span,
            opcode::opcode("JUMP_BACKWARD_NO_INTERRUPT").expect("JUMP_BACKWARD_NO_INTERRUPT 在表里"),
            loop_label,
            true,
        );
        self.mark_label(done);
        self.emit_named(span, "END_SEND", 0);
        if discard {
            self.emit_named(span, "POP_TOP", 0);
        }
        Ok(())
    }

}
