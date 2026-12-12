# NEXT（2026-12-12 · JIT int/ord/bool）

- **HEAD**：`3d8ae28b`（本轮 370 之前）
- **本轮**：纯内建 int/ord/bool（native＋wasm B）；bool 结果 KIND_BOOL；A 回落。
- **实测**：native/B work=300/366 编译；E10 `conv` PASS（71.5×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：ord 字符串常量、min/max 三参、一般非尾调用、无条件 break。
