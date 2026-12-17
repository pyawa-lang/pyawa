# NEXT（2026-12-15 · 大整数值结果）

- **HEAD**：`bd75ca59`（本轮之前）
- **本轮**：value helper 对 int 对象结果解包为 i64；容器/自定义仍回落。
- **实测**：native/B fact(10)=3628800；E10 fact_value PASS；20.5×。
- **闸门**：check.py 20/20；slowcheck 待跑。
- **下一步**：通用对象结果续用 / 非尾调用所有权。
