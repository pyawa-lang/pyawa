# NEXT（2026-12-13 · P0 wasmparser 校验）

- **HEAD**：`51c6e96d`（本轮之前）
- **本轮**：生成 wasm 后 wasmparser 校验；新增 `BlockReason::WasmValidation`。
- **实测**：B 0 警告；E10 全 PASS（28.5×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：P1 wasmprinter WAT 调试开关。
