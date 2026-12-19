// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 发一个**类型参数的构造** ✓（task-24 收口 ①，`dis` 逐条实测）：
/// 无 bound/default ⇒ `LOAD_CONST name; CALL_INTRINSIC_1 7` ✓；
/// 有 `bound` ⇒ `<惰性 thunk>; CALL_INTRINSIC_2 2 (TYPEVAR_WITH_BOUND)` ✓；
/// 有 `default` ⇒ `<惰性 thunk>; CALL_INTRINSIC_2 5 (SET_TYPEPARAM_DEFAULT)` ✓；
/// 最后统一 `COPY 1; STORE_DEREF/STORE_FAST` ✓（位点取**整条参数**的跨度 ✓）。
pub(crate) fn emit_type_param(
    shell: &mut Emitter,
    param: &TypeParam,
    referenced: &[String],
) -> Result<(), CompileError> {
    let whole = param.span;
    let slot = shell_type_param_slot(&shell.unit, &param.name, referenced);
    let constant = shell.intern_constant(Constant::Str(param.name.clone()));
    shell.emit_indexed(whole, "LOAD_CONST", constant);
    if let Some(bound) = param.bound.as_ref() {
        emit_param_thunk(shell, &param.name, bound.span(), bound)?;
        shell.emit_named(whole, "CALL_INTRINSIC_2", 2);
    } else {
        shell.emit_named(whole, "CALL_INTRINSIC_1", 7);
    }
    if let Some(default) = param.default.as_ref() {
        emit_param_thunk(shell, &param.name, default.span(), default)?;
        shell.emit_named(whole, "CALL_INTRINSIC_2", 5);
    }
    shell.emit_named(whole, "COPY", 1);
    if referenced.iter().any(|item| item == &param.name) {
        shell.emit_indexed(whole, "STORE_DEREF", slot);
    } else {
        shell.emit_indexed(whole, "STORE_FAST", slot);
    }
    Ok(())
}

