# NEXT（2026-12-09 · 阶段 0／1 ＋ 位运算与整数键快路已落地）

- **HEAD**：`cbf26ad`（`main`；本轮接在它后面，提交后更新此号）
- **本战役（`ADR-006`／`docs/DESIGN-JIT.md` §8）**：**阶段 0** 下标形状 IC（帧里按偏移的
  `ShapeCacheEntry`，`kind` 6／7；判定拆 `resolve_*_route` ＋ `dispatch_*`，慢路与快路同一条）
  ＋ 精确标量快路（`unhashable_key_type` 早退、`int == int` 直接比值）
  ＋ **阶段 1** 接缝（`Instance.jit_entry`／`CodeObject.jit_token`／`JitOutcome` 两态，
  **执行器一处都不读**）＋ round 342 **`int` 位运算标签快路**（AND／OR／XOR 含 INPLACE）
  ＋ round 343 **dict 精确 `int` 键快路**（哈希直算；范围卡 `|v| ≤ 2^53`，与通用路逐位同值；
  通用路要先走 `IntValue → BigInt → f64`，`BigInt` 载荷是 `Vec<u32>` ⇒ 每个键分配一次）
- **实测（`tools/bench_probes.py`，参照＝`Lib/` 前置的 3.14.4 口径，5 轮中位）**：

  | 探针 | 本轮 | 本战役前 |
  |---|---|---|
  | `fib26` | 9.38× ／ 89.3 ns | 9.46× |
  | `sumr900` | 11.49× ／ 497.2 ns | 9.27× |
  | `loop_sum` | 4.36× ／ 93.1 ns | —— |
  | `method_call` | 9.44× ／ 309.0 ns | —— |
  | `dict_lookup` | **6.81× ／ 197.1 ns** | 23.24× ／ 670.8 ns |
  | 几何 | 7.87× | —— |

  `dict_lookup` 拆账：每轮固定成本 ≈118 ns、`i & 1023` ≈30 ns、dict 下标 ≈54 ns
- **新增语义回归**：`subscript_ic_reuse.py`、`int_bitwise_fast.py`、`dict_int_key_fast.py`
  （`True == 1` 同键、外部 `__hash__` 与 `hash(5)` 同值、int 子类自带 `__eq__`、
  `2**53+1` 超界回落、float 与 int 同桶）⇒ 语料 **417** 条全过
- **闸门**：`tests/ci/check.py` **20/20**；`tools/slowcheck.sh --release` **12/12**（1909 s）；
  对拍 **417/417**（新差异 0）
- **本机对拍前置（别踩）**：`PYAWA_REFERENCE_PYTHON=$PWD/target/ref-python/bin/python3.14`
  —— wrapper 把仓库 `Lib/` 前置后 exec 系统 3.14.6（`MS-16` 钉 3.14.4）；缺它
  `lib_encodings_aliases` 报 `333 vs 341` 是**假差异**。`target/` 被清掉需重建
- **未决（JIT 线）**：
  - **U1（待拍板）**：`dict_lookup` 已 23.24× → 6.81×，但离 §6 的 ≤0.5× 仍远
    （「阶段 0 预期 ≈1.0×」**未证实**）。剩余成本已转为**每轮固定成本**（≈118 ns，对 CPython
    ≈20 ns）⇒ 需用户定：重定「≤5× Lua」门，还是继续（那属已封顶的循环／帧战役）
  - U2 热点阈值、U3 内联 ABI、U4 Cranelift 版本、U5 缓存上限、U6 wasm、U7 trace、U8 阶段 3b
- **下一步（待授权）**：① U1 拍板；② 继续则 **阶段 2**＝`crates/pyawa-jit/` 只做热点计数与
  §4.4 谓词判定（不生成代码）；③ 或回去攻每轮固定成本（`fib26`／`loop_sum`／`dict_lookup`
  三项共同的底盘）
- **如实边界（沿用）**：`FRAME_POOL_CAP`＝默认递归上限 1000；`setrecursionlimit` 升到 10000
  的部分照旧逐层分配，常驻量＝程序实际到达过的最大深度（深度 900 峰值 RSS 9.6 MB）
