# NEXT（2026-12-15 · 自递归直接 runner）

- **HEAD**：`20cfb281`（本轮之前）
- **本轮**：self runner 经 call_callable 函数路径消费；JIT tail helper 自调用走它。
- **实测**：native/B fib_tail 一致；E10 tail_recursion PASS；E10 28.1×。
- **闸门**：check.py 20/20；slowcheck 待跑。
- **下一步**：非尾递归结果续用；自调用性能测量/优化。
