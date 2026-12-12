# NEXT（2026-12-12 · JIT range 运行时 step）

- **HEAD**：`be9c770d`（本轮 364 之前）
- **本轮**：range step 参数/负数/0 运行时分支（native＋wasm B）；零值/非 int 回落；A 回落。
- **实测**：native/B 14/25/ValueError；range 各形态编译；E10 `range_step_var` PASS（76.8×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：break、`for x in values`、一般非尾调用/方法调用。
