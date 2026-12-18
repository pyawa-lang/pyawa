// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! P3：Rust 侧 wasm 测试宿主（wasmi）跑 wasm-encoder 生成的模块。
//!
//! 这里不依赖 Node/浏览器；用来验证“生成物能被 Rust 宿主执行”的基础设施。

use wasm_encoder::{
    CodeSection, ExportKind, ExportSection, Function, FunctionSection, Instruction, Module,
    TypeSection, ValType,
};

#[test]
fn wasmi_runs_wasm_encoder_module() {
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

    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, &bytes[..]).expect("wasmi 编译");
    let mut store = wasmi::Store::new(&engine, ());
    let instance = wasmi::Instance::new(&mut store, &module, &[]).expect("wasmi 实例化");
    let answer = instance
        .get_typed_func::<(), i32>(&store, "answer")
        .expect("导出 answer");
    assert_eq!(answer.call(&mut store, ()).expect("执行"), 42);
}
