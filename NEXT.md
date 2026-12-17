# NEXT（2026-12-15 · 纯帧非尾值调用 native）

- **HEAD**：`a69fa5c7`（本轮之前）
- **本轮**：纯帧非尾 CALL value_calls + native value helper/codegen；wasm/A 拒绝。
- **实测**：native fact(10)=3628800；整帧编译1次、回落2次。
- **闸门**：check.py 20/20；slowcheck 待跑。
- **下一步**：wasm B 值调用同步；对象结果续用。
