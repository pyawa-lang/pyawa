# NEXT（2026-12-15 · 无回边递归热度门）

- **HEAD**：`98c0e764`（本轮之前）
- **本轮**：无回边函数 executions<8 不编译；第 8 帧起整帧 JIT。
- **实测**：native fib_tail 4 次整帧；E10 tail_recursion B compiledRuns=4；E10 20.7×。
- **闸门**：check.py 20/20、native/wasm 0 警告；slowcheck 待跑。
- **下一步**：自递归直接调用（native）、非尾递归结果续用。
