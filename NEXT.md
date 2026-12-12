# NEXT（2026-12-12 · JIT range body if/else）

- **HEAD**：`97b893b7`（本轮 360 之前）
- **本轮**：range body 支持 if/else/continue/内层 while（跳转重映射）；break 仍回落；A 回落。
- **实测**：native/B sum_if=12、sum_cont=13、sum_else=-3、nested_while=6 全编译；sum_break 回落得 1；E10 `range_if` PASS（61.7×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：break、range 多参数、`for x in values`、一般非尾调用/方法调用。
