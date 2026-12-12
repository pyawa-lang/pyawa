# NEXT（2026-12-12 · JIT 丢弃结果 CALL）

- **HEAD**：`4b73c180`（本轮 372 之前）
- **本轮**：非尾 CALL 丢弃结果（`f(x);return 0`）；out=null discard 模式；A 回落。
- **实测**：native/B run=6/0 编译；对象丢弃；异常；E10 `call_discard` PASS（75.9×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：结果参与后续计算的一般非尾调用、全局 callable、无条件 break。
