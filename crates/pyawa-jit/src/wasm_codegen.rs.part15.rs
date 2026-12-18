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

