# NEXT（2026-12-15 · Tier 2 loop-region）

- **HEAD**：`3ee1a346`（本轮之前）
- **本轮**：native loop-region JIT（纯整数 while）；core 回边钩子；合成 Plan/出口 PC。
- **实测**：1M 循环 0.202s → 0.008s（约24×），输出一致。
- **闸门**：check.py 20/20、native check 0 警告；E10/slowcheck 待复跑。
- **下一步**：补 region 测试/台账，再扩 range/for 与 wasm B。
