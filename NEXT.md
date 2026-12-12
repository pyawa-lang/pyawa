# NEXT（2026-12-12 · JIT STORE_ATTR）

- **HEAD**：`27c6dd65`（本轮 353 之前）
- **本轮**：`STORE_ATTR` 通过帧内写缓冲接进 native 与 wasm B；成功提交、回落丢弃；A 案回落。
- **实测**：native/B `store_attr` 1000/1000（compiledRuns=1）；`store_bail` 3（无回滚双写）；class attr/property/`__setattr__` 都回落；E10 PASS（68.4×）。
- **闸门**：native check 0 警告、`cargo test -p pyawa-jit` 待结果；check.py 20/20；slowcheck 待跑。
- **下一步**：CALL 调用桥（JIT↔解释器/JIT），再容器/range。
