# NEXT（2026-12-10 · 整数子集已扩，探针仍 1/5）

- **HEAD**：`9d25733`（`main`；本轮接在它后面）
- **本轮（round 348）**：整帧整数白名单加上 `JUMP_FORWARD`、`//`、`%`、`&`、`|`、`^`、
  `<<`、`>>`、一元 `-`／`~` 及对应增强赋值。`pyawa-core` 与两态契约不动。
- **先修落穿**：`JUMP_FORWARD` 同时进 `is_terminator` 和「无落穿」名单。漏一处会把
  `else` 体算进 `if` 体。
- **语义**：`//`／`%` 向负无穷取整。除零、`i64::MIN // -1`、移位越界、左移装不进 `i64`
  都回落。wasm 位运算只覆盖 **int32**（JS 截断），超出回落；native 是完整 `i64`。
- **明确不收**：`NB_TRUE_DIVIDE`、`NB_POWER`、`NB_SUBSCR`、`JUMP_IF_*_OR_POP`。
- **覆盖率门**：`tests/coverage.rs` **20/20** 条整数循环进 JIT（`compiled_runs ≥ 1`、
  片段 `assert` 通过）。探针仍 **1/5**：`loop_sum` **0.10×**；`fib26` 10.43×、
  `sumr900` 13.11×、`method_call` 10.34×、`dict_lookup` 6.95×（都没进 JIT）。
- **E10**：带 `else` 的 `countdown_if` 跑完；`int32_mask`（移出 int32）回落且与关态逐字节相同。
  性能门复跑：解释器 246.0 → JIT 11.4 ns/轮（21.6×）。
- **未决**：U3（调用内联）、U5（LRU）、U8（热块／阶段 3b）、消 `switch(pc)`、
  WebKit／ArkWeb 实测。
- **下一步（待授权）**：阶段 3b 冲 `fib26`／`method_call`，或先做「首次回落就停试」的止损。
- **本机对拍前置**：`PYAWA_REFERENCE_PYTHON=$PWD/target/ref-python/bin/python3.14`。
  缺它 `lib_encodings_aliases` 的 `333 vs 341` 是假差异。
- **闸门**：`tests/ci/check.py` **20/20**；`tools/slowcheck.sh --release` **12/12**（墙钟 673 s）。
- **如实边界**：`MAX_CODE_UNITS` 仍 512；wasm 回边不轮询中断；CSP 无 `unsafe-eval` 自动退化。
