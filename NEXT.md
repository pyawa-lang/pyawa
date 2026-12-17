# NEXT（2026-12-15 · wasm 对象结果 ownership）

- **HEAD**：`33cf459c`（本轮之前）
- **本轮**：wasm helper allow_object=true；codegen object kind；run 释放/接管。
- **实测**：B fact(21) 输出一致；E10 fact_value/tail_recursion PASS；27.4×。
- **闸门**：check.py 20/20；slowcheck 待跑。
- **下一步**：对象参与后续计算/返回；对象所有权续执。
