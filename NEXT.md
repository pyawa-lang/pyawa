# NEXT（2026-12-12 · JIT min/max 三参）

- **HEAD**：`da749dc1`（本轮 371 之前）
- **本轮**：min/max 三参（id8/9，第三 payload/kind ABI）；A 回落。
- **实测**：native/B work=37、min3=4、max3=9 编译；E10 `minmax3` PASS（65.2×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：min/max 四参、一般非尾调用、无条件 break。
