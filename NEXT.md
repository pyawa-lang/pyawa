# NEXT（2026-12-12 · JIT dict int 键读写）

- **HEAD**：`4636eb44`（本轮 379 之前）
- **本轮**：dict 精确 int 键读/写（写缓冲提交）；A 回落。
- **实测**：native/B f=36/0、commit=13；E10 `dict_int` PASS（67.3×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：对象比较/算术、一般非尾调用、方法调用。
