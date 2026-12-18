// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! P1 调试工具：把一个 `.wasm` 文件打成 WAT。
//!
//! 用法：
//! ```text
//! cargo run -p pyawa-jit --example wasm_wat -- /path/to/module.wasm
//! ```
//!
//! 生成的模块可以从浏览器/宿主侧 dump 出来后用它对照指令；不参与运行时。

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("用法: wasm_wat <module.wasm>");
        std::process::exit(2);
    };
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("读取 {path} 失败: {error}");
            std::process::exit(1);
        }
    };
    match wasmprinter::print_bytes(&bytes) {
        Ok(text) => print!("{text}"),
        Err(error) => {
            eprintln!("反汇编 {path} 失败: {error}");
            std::process::exit(1);
        }
    }
}
