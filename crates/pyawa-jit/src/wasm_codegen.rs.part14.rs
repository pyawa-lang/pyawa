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

