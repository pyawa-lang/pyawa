# NEXT（2026-12-15 · 核心 JIT runner 接缝）

- **HEAD**：`85403c8e`（本轮之前）
- **本轮**：新增 `execute_with_jit_runner`（frame guard + JIT entry，fallback 返回 None）。
- **验证**：native check 0 警告；check.py 20/20。
- **闸门**：slowcheck 待跑。
- **下一步**：把 call_callable 函数尾段接 runner，做 native self-call helper。
