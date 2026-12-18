// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! P3：wasm-smith 生成随机模块 + wasmparser 校验（模糊测试基础设施）。
//!
//! 只验证“生成→字节→校验”这条 Rust 工具链；不执行随机模块。

use wasmparser::Validator;

#[test]
fn wasm_smith_modules_validate() {
    let mut data = vec![0u8; 8192];
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut validated = 0usize;
    for _ in 0..16 {
        for byte in &mut data {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            *byte = (state >> 33) as u8;
        }
        let mut unstructured = arbitrary::Unstructured::new(&data);
        let Ok(module) = wasm_smith::Module::new(Default::default(), &mut unstructured) else {
            continue;
        };
        let bytes = module.to_bytes();
        Validator::new()
            .validate_all(&bytes)
            .expect("wasm-smith 生成物应通过 wasmparser 校验");
        validated += 1;
    }
    assert!(validated > 0, "没有生成任何模块");
}
