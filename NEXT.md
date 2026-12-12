# NEXT（2026-12-12 · JIT range 常量负 step）

- **HEAD**：`5ec8853a`（本轮 363 之前）
- **本轮**：`range(start, stop, 常量 step)` 支持负常量（native＋wasm B）；step 参数/0 回落；A 回落。
- **实测**：native/B down=14、up=25 编译；step 参数回落；E10 `range_neg_step` PASS（70.6×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：step 参数、break、`for x in values`、一般非尾调用/方法调用。
