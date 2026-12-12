# NEXT（2026-12-12 · JIT for x in list/tuple）

- **HEAD**：`1867b7d6`（本轮 367 之前）
- **本轮**：`for x in values`（精确 list/tuple）隐藏下标改写（native＋wasm B）；Plan 增 extra/initialized locals；A 回落。
- **实测**：native/B total 60/6、sum_if 50、break 1、continue 8 编译；非 int 元素回落；E10 `for_each` PASS（65.3×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：其它可迭代、无条件 break、一般非尾调用/方法调用。
