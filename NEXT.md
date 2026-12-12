# NEXT（2026-12-12 · JIT range(start, stop)）

- **HEAD**：`38b9f666`（本轮 361 之前）
- **本轮**：`range(stop)`／`range(start, stop)` 改写进 native 与 wasm B；3 参数 step 回落；A 回落。
- **实测**：native/B 18/0/0；range_if 6；3 参回落 9；E10 `range_2arg` PASS（43.6×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：3 参数 step、break、`for x in values`、一般非尾调用/方法调用。
