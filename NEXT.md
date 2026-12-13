# NEXT（2026-12-13 · JIT 尾部 list/tuple 加法）

- **HEAD**：`3fafeaf6`（本轮 391 之前）
- **本轮**：尾部 list+list、tuple+tuple（新对象 TAG_OBJECT）；A 回落。
- **实测**：native/B [1,2]、(1,2) 编译；E10 `list_add` PASS（28.4×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：非尾对象算术/结果续用、对象方法结果。
