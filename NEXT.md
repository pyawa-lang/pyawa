# NEXT（2026-12-12 · JIT sum 双参）

- **HEAD**：`836bfd9c`（本轮 382 之前）
- **本轮**：sum(容器, start)；A 回落。
- **实测**：native/B sum2=32/38 编译；E10 `sum_start` PASS（71.9×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：对象比较/算术、方法调用、一般非尾结果使用。
