# NEXT（2026-12-12 · JIT pow 三参）

- **HEAD**：`33e9bdb5`（本轮 378 之前）
- **本轮**：pow(a,b,m) 模幂；A 回落。
- **实测**：native/B work=31、pow3=1/2/24 编译；E10 `pow3` PASS（69.8×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：对象比较/算术、一般非尾调用、方法调用。
