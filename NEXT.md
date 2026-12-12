# NEXT（2026-12-12 · JIT pow 双参）

- **HEAD**：`05a33b9b`（本轮 377 之前）
- **本轮**：纯内建 pow(a,b)；A 回落。
- **实测**：native/B work=31、pow=1024 编译；E10 `pow` PASS（61.0×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：pow 三参、对象比较/算术、一般非尾调用、方法调用。
