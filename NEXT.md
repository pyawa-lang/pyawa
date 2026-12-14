# NEXT（2026-12-15 · 无回边尾调用递归）

- **HEAD**：`d194aa42`（本轮之前）
- **本轮**：允许无回边 tail/discard 调用整帧；修复 wasm 递归重入 SCRATCH；E10 tail_recursion。
- **实测**：native/B fib_tail 编译；E10 全 PASS（21.5×）；fact 仍拒。
- **闸门**：check.py 20/20；slowcheck 待跑。
- **下一步**：自递归直接调用（native 先）、非尾递归结果续用。
