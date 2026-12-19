// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 发一个 `bound`／`default` 的**惰性 thunk** ✓（`.format` 形参 ＋ 守卫 ＋ 值 ＋ `RETURN_VALUE` ✓，
/// 与别名 thunk 同形 ✓）＋ 它前面的 `LOAD_CONST (1,)`／`MAKE_FUNCTION`／`SET_FUNCTION_ATTRIBUTE 1` ✓。
/// 位点：`RESUME` 取合成 ✓，守卫／收尾取 **bound／default 表达式**的跨度 ✓（实测 `[T: int = str]`）。
pub(crate) fn emit_param_thunk(
    shell: &mut Emitter,
    name: &str,
    guard: Span,
    expression: &Expression,
) -> Result<(), CompileError> {
    let unit = CompiledUnit {
        name: name.to_owned(),
        qualname: name.to_owned(),
        argcount: 1,
        posonlyargcount: 1,
        kwonlyargcount: 0,
        nlocals: 1,
        // thunk 嵌在外壳函数里 ⇒ `CO_NESTED`（参照实测 0x13 ✓）。
        flags: 0x13,
        firstlineno: 1,
        names: Vec::new(),
        varnames: vec![".format".to_owned()],
        cellvars: Vec::new(),
        freevars: Vec::new(),
        demanded: Vec::new(),
        constants: Vec::new(),
        code: Vec::new(),
        positions: Vec::new(),
        exceptiontable: Vec::new(),
    };
    let mut thunk = Emitter::blank(shell.mode, shell.tier, name, ScopeKind::Function, unit, guard);
    thunk.emit_named(
        Span::new(guard.line_start, guard.line_start, 0, 0),
        "RESUME",
        0,
    );
    thunk.emit_named(guard, "LOAD_FAST_BORROW", 0);
    thunk.intern_constant(Constant::Int(2));
    thunk.emit_named(guard, "LOAD_SMALL_INT", 2);
    thunk.emit_named(guard, "COMPARE_OP", 132);
    let end = thunk.new_label();
    thunk.emit_jump(
        guard,
        opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"),
        end,
    );
    thunk.emit_named(guard, "NOT_TAKEN", 0);
    thunk.emit_named(guard, "LOAD_COMMON_CONSTANT", 1);
    thunk.emit_named(guard, "RAISE_VARARGS", 1);
    thunk.mark_label(end);
    thunk.emit_expression(expression)?;
    thunk.emit_named(guard, "RETURN_VALUE", 0);
    let thunk = thunk.finish_shell()?;
    let defaults = shell.intern_constant(Constant::Tuple(vec![Constant::Int(1)]));
    shell.emit_indexed(guard, "LOAD_CONST", defaults);
    let index = shell.intern_constant(Constant::Code(Box::new(thunk)));
    shell.emit_indexed(guard, "LOAD_CONST", index);
    shell.emit_named(guard, "MAKE_FUNCTION", 0);
    shell.emit_named(guard, "SET_FUNCTION_ATTRIBUTE", 1);
    Ok(())
}

