# NEXT（2026-12-13 · wasm_codegen 迁移 wasm-encoder）

- **HEAD**：`279c1d8d`（本轮之前）
- **本轮**：`wasm_codegen.rs` 的模块段/局部/指令流改用 `wasm-encoder 0.264.0`；
  native 依赖不变，wasm 目标单独依赖。
- **验证**：native check 0 警告；wasm B 构建 0 警告；E10 全 PASS（27.2×）。
- **待跑**：`cargo test -p pyawa-jit`、`check.py`、`slowcheck`。
- **下一步**：是否引入 binaryen 优化、或做模块字节对比；递归/非尾续执仍不在本轮范围。
