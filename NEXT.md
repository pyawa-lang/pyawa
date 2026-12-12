# NEXT（2026-12-12 · JIT dict 下标）

- **HEAD**：`700e551b`（本轮 357 之前）
- **本轮**：dict 的 str 键 + int 值读/写（写缓冲）进 native 与 wasm B；A 案回落。
- **实测**：native/B dict get/set 2/9；list+str/dict+int/非 int 值/tuple 都回落；E10 `dict_subscr` PASS（68.6×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：`FOR_ITER`/`range`、非尾调用/方法调用、dict 其它键型。
