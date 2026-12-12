# NEXT（2026-12-12 · JIT len/abs 纯内建）

- **HEAD**：`324b091f`（本轮 358 之前）
- **本轮**：纯内建 `len`/`abs` 非尾调用快路（native＋wasm B）；入口守卫仍指向同一 builtin；A 案回落。
- **实测**：native/B 60/6/4/3 全编译；TypeError/全局重绑都回落一致；E10 `len_loop` PASS（74.7×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：`FOR_ITER`/`range`、一般非尾调用/方法调用、dict 其它键型。
