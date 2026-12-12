# NEXT（2026-12-12 · JIT range if-break）

- **HEAD**：`2bf34179`（本轮 365 之前）
- **本轮**：`if cond: break` 进 range 改写（POP_TOP → 跳出口）；裸 POP_TOP/无条件 break 回落；A 回落。
- **实测**：native/B sum_break=1、sum_break_else=26 编译；E10 `range_break` PASS（31.0×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：无条件 break、`for x in values`、一般非尾调用/方法调用。
