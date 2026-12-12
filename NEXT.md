# NEXT（2026-12-12 · JIT 窄 range 循环）

- **HEAD**：`8ec7a45d`（本轮 359 之前）
- **本轮**：`for i in range(n)` 窄改写（native＋wasm B）；range 全局守卫；A 回落。
- **实测**：native/B 45/0/0；重绑 range 回落；body 写 i/读 i/if/break/continue 全回落一致；E10 `range_loop` PASS（72.1×）。
- **闸门**：native check 0 警告、cargo test 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：`for x in values`、break/continue/if、range 多参数、一般非尾调用/方法调用。
