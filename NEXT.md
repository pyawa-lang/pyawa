# NEXT（2026-12-15 · 自调用 ABI）

- **HEAD**：`4c3356b2`（本轮之前）
- **本轮**：Instance.current_function ABI；函数执行期间保留当前函数对象。
- **验证**：native check 0 警告；check.py 20/20。
- **闸门**：slowcheck 待跑。
- **下一步**：JIT self-call helper（native）/直接帧调用；wasm 同步；非尾结果续用。
