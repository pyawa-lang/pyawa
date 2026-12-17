# NEXT（2026-12-15 · wasm 递归默认退回）

- **HEAD**：`86aac331`（本轮之前）
- **本轮**：jit_recursion_enabled、CodeObject.jit_skip、wasm opt-in API、E10 配置。
- **实测**：B 默认递归不编译，无慢回退；E10 全 PASS。
- **闸门**：check.py 20/20；slowcheck 待跑。
- **下一步**：native 通用计时收益门；B 内部直接调用后再评估默认。
