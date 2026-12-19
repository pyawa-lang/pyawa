// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
mod builder;
mod instructions;
mod operators;

use super::*;

/// 生成一份 wasm 模块。
pub(crate) fn emit(
    plan: &Plan,
    _token: u32,
    intrinsics: &std::collections::HashMap<usize, u8>,
) -> Result<Vec<u8>, BlockReason> {
    let analysis = analyze(plan)?;
    let mut emitter = Emitter::new(plan, &analysis, intrinsics);
    emitter.emit()?;
    let bytes = emitter.finish();
    // P0：编码完成后先做一次 wasm 校验；浏览器还会再校验，但这里失败能给出
    // Pyawa 自己的编译期原因，也避免把非法模块交给 `WebAssembly.Module`。
    if let Err(_error) = wasmparser::Validator::new().validate_all(&bytes) {
        #[cfg(debug_assertions)]
        eprintln!("pyawa-jit: 生成 wasm 校验失败: {_error}");
        return Err(BlockReason::WasmValidation);
    }
    Ok(bytes)
}


struct Emitter<'a> {
    plan: &'a Plan,
    analysis: &'a Analysis,
    code: Vec<WasmInstruction<'static>>,
    nlocals: usize,
    stacksize: usize,
    i64_base: usize,
    i32_base: usize,
    tmp_a: usize,
    tmp_b: usize,
    tmp_c: usize,
    tmp_d: usize,
    pc: usize,
    intrinsics: &'a std::collections::HashMap<usize, u8>,
}

