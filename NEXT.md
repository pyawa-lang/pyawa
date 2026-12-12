# NEXT（2026-12-12 · JIT 只读 NB_SUBSCR）

- **HEAD**：`7ee6843a`（本轮 355 之前）
- **本轮**：只读 `NB_SUBSCR`（精确 list/tuple 的 int，负下标）进 native 与 wasm B；A 案回落。
- **实测**：native/B `subscr` 20/5（compiledRuns=2）；越界/非 int/dict 都回落；E10 `subscript` PASS（68.3×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：`FOR_ITER`/`range`、`STORE_SUBSCR`、非尾调用/方法调用。
