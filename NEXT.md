# NEXT（2026-12-12 · JIT sum bool 元素）

- **HEAD**：`742c8e66`（本轮 383 之前）
- **本轮**：sum 容器 bool 元素（1/0）；A 回落。
- **实测**：native/B sum bool=4 编译；E10 `sum_bool` PASS（71.4×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：对象比较/算术、方法调用、一般非尾结果使用。
