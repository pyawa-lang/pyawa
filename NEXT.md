# NEXT（2026-12-12 · JIT 尾调用 CALL）

- **HEAD**：`6a433fa3`（本轮 354 之前）
- **本轮**：尾调用 `CALL` 桥（native＋wasm B）；`JitOutcome::Raised`；异常不回落、调用前提交写缓冲；A 案回落。
- **实测**：`apply(twice,21)`=42、`ident`/`abs`/0 参/双参/None/bool/大整数；`boom` 只调用 1 次；E10 `call_tail` PASS。
- **闸门**：native check 0 警告、cargo test 全绿；check.py 20/20；slowcheck 待跑。
- **下一步**：非尾调用（需要把调用结果安全接回影子栈/异常状态）、方法调用、容器/range。
