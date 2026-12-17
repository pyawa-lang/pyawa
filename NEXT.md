# NEXT（2026-12-15 · Unprofitable 跳入口）

- **HEAD**：`6e76f09f`（本轮之前）
- **本轮**：Unprofitable 同步 set_jit_skip，core 后续不再进 JIT 入口。
- **实测**：fib_tail 持平/小值加速；fib/fact/loop 保持收益。
- **闸门**：check.py 20/20；slowcheck 待跑。
- **下一步**：通用计时型收益门；B 内部直接调用。
