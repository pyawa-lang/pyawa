# NEXT（2026-12-15 · 非尾值调用 wasm 同步）

- **HEAD**：`6990322e`（本轮之前）
- **本轮**：wasm B value call import/helper/codegen；E10 fact_value。
- **实测**：native/B fact(10)=3628800；B compiledRuns=1、fallbacks=2；E10 26.9×。
- **闸门**：check.py 20/20；slowcheck 待跑。
- **下一步**：对象结果续用/值栈所有权；非尾调用通用化。
