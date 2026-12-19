// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! P1：WAT 调试工具链的最小回归（wasm-encoder 生成 → wasmprinter 反汇编）。

use wasm_encoder::{
    CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction, Module,
    TypeSection, ValType,
};

#[test]
fn wasm_encoder_output_prints_as_wat() {
    let mut types = TypeSection::new();
    types.ty().function([], [ValType::I32]);

    let mut functions = FunctionSection::new();
    functions.function(0);

    let mut exports = ExportSection::new();
    exports.export("answer", ExportKind::Func, 0);

    let mut function = Function::new([]);
    function.instruction(&Instruction::I32Const(42));
    function.instruction(&Instruction::End);

    let mut code = CodeSection::new();
    code.function(&function);

    let mut module = Module::new();
    module
        .section(&types)
        .section(&functions)
        .section(&exports)
        .section(&code);
    let bytes = module.finish();

    let text = wasmprinter::print_bytes(&bytes).expect("WAT 反汇编");
    assert!(text.contains("(export \"answer\" (func 0))"), "{text}");
    assert!(text.contains("i32.const 42"), "{text}");
}
