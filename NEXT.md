# NEXT（2026-12-12 · JIT range 常量正 step）

- **HEAD**：`fbb6d1a4`（本轮 362 之前）
- **本轮**：`range(start, stop, 常量正 step)` 改写（native＋wasm B）；step 参数/负数/0 回落；A 回落。
- **实测**：native/B step=2 得 25、step=3 得 12 编译；step 参数回落 25/45/0；E10 `range_step` PASS（61.9×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：step 参数/负数、break、`for x in values`、一般非尾调用/方法调用。
