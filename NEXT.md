# NEXT（2026-12-15 · 性能驱动递归 JIT）

- **HEAD**：`9901b102`（本轮之前）
- **本轮**：call_function_direct、entry_fast、Rc 机器码、栈影子数组、轻量帧链、tail_only 对象收益门。
- **实测**：fib(30) 1.14× 加速；fact 快约 1.1×；loop 28×；fib_tail 接近持平/略慢。
- **闸门**：check.py 20/20；slowcheck 待跑。
- **下一步**：wasm B 同步收益门；更通用的自适应计时门。
