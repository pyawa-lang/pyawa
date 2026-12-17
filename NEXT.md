# NEXT（2026-12-15 · wasm 快速入口）

- **HEAD**：`f7129741`（本轮之前）
- **本轮**：wasm cached_prepare/entry_fast、栈数组、Unprofitable 预检。
- **实测**：B fib 1.31× 慢、fact 仍慢；E10 29.2×。
- **闸门**：check.py 20/20；slowcheck 待跑。
- **下一步**：B 递归默认退回/opt-in；wasm 内部直接调用。
