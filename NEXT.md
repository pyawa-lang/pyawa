# NEXT（2026-12-12 · JIT STORE_SUBSCR）

- **HEAD**：`03627244`（本轮 356 之前）
- **本轮**：`STORE_SUBSCR` 帧内写缓冲（精确 list 的 int；负下标；成功提交、回落丢弃）进 native 与 wasm B；A 案回落。
- **实测**：native/B 9/[1,9,3]；写后除零 [1,9,3]；尾调用前提交 read 见 7；负下标别名 7；E10 `store_subscr` PASS（65.4×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：`FOR_ITER`/`range`、非尾调用/方法调用、dict 写。
