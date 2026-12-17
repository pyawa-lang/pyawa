# NEXT（2026-12-15 · 逐帧 current_function）

- **HEAD**：`2a33841f`（本轮之前）
- **本轮**：pending_function + FrameSlot CurrentFunctionGuard；deferred frame 当前函数正确。
- **实测**：native fact(21) 整帧14次/回落0。
- **闸门**：check.py 20/20；slowcheck 待跑。
- **下一步**：验证 B fact_big；通用对象算术收尾。
