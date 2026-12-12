# NEXT（2026-12-12 · JIT sum 单参）

- **HEAD**：`ae6aab08`（本轮 381 之前）
- **本轮**：纯内建 sum(容器)（精确 int 元素）；A 回落。
- **实测**：native/B sum list/tuple/dict/set=12/18/6/12 编译；E10 `sum` PASS（69.6×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：sum 双参、对象比较/算术、方法调用、一般非尾结果使用。
