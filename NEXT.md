# NEXT（2026-12-09 · 阶段 0／1 ＋ 位运算快路已落地）

- **HEAD**：`dff1b76`（`main`；本轮接在它后面，提交后更新此号）
- **本战役（`ADR-006`／`docs/DESIGN-JIT.md` §8）**：**阶段 0** 下标形状 IC（帧里按偏移的
  `ShapeCacheEntry`，`kind` 6／7；判定拆 `resolve_*_route` ＋ `dispatch_*`，慢路与快路同一条）
  ＋ 精确标量快路（`unhashable_key_type` 早退、`int == int` 直接比值）
  ＋ **阶段 1** 接缝（`Instance.jit_entry`／`CodeObject.jit_token`／`JitOutcome` 两态，
  **执行器一处都不读**）
  ＋ round 342 的 **`int` 位运算标签快路**（`NB_AND`／`NB_OR`／`NB_XOR` 含 INPLACE；
  非精确 `int`／大整数／子类自动回落，覆写的 `__and__` 不会被跳过）
- **实测（`tools/bench_probes.py`，参照＝`Lib/` 前置的 3.14.4 口径，5 轮中位）**：

  | 探针 | 本轮 | 本战役前 |
  |---|---|---|
  | `fib26` | 9.55× ／ 91.1 ns | 9.46× |
  | `sumr900` | 12.75× ／ 509.4 ns | 9.27× |
  | `loop_sum` | 4.46× ／ 99.1 ns | —— |
  | `method_call` | 9.66× ／ 317.3 ns | —— |
  | `dict_lookup` | **7.76× ／ 225.6 ns** | 23.24× ／ 670.8 ns |
  | 几何 | 8.36× | —— |

  `dict_lookup` 拆账（实测）：每轮固定成本 ≈120 ns、`i & 1023` 由 140 → ≈35 ns、
  dict 下标本身 ≈84 ns ⇒ 剩余大头已不在下标分派。
- **新增语义回归**：`subscript_ic_reuse.py`（路线切换／类字典变更作废／读写各一）、
  `int_bitwise_fast.py`（负数／零／跨 i64 大整数／`bool`／int 子类覆写 `__and__`／就地 `&=`）
  ⇒ 语料 **416** 条全过
- **闸门**：`tests/ci/check.py` **20/20**；`tools/slowcheck.sh --release` **12/12**（967 s）；
  对拍 **416/416**（新差异 0）
- **本机对拍前置（别踩）**：`PYAWA_REFERENCE_PYTHON=$PWD/target/ref-python/bin/python3.14`
  —— wrapper 把仓库 `Lib/` 前置后 exec 系统 3.14.6（`MS-16` 钉 3.14.4）；缺它
  `lib_encodings_aliases` 报 `333 vs 341` 是**假差异**。`target/` 被清掉需重建
- **未决（JIT 线）**：
  - **U1（待拍板）**：`dict_lookup` 已从 23.24× 降到 7.76×，但离 §6 的 ≤0.5× 仍远
    （设计里「阶段 0 预期 ≈1.0×」**未证实**）。剩余成本在哈希／查键／帧进出 ⇒
    需用户定：**重定「≤5× Lua」门**，还是**继续优化 core**
  - U2 热点阈值、U3 内联 ABI、U4 Cranelift 版本、U5 缓存上限、U6 wasm、U7 trace、U8 阶段 3b
- **下一步（待授权）**：① U1 拍板；② 继续则 **阶段 2**＝`crates/pyawa-jit/` 只做热点计数与
  §4.4 谓词判定（不生成代码）；③ 不碰 JIT 则查 dict 精确 int 键的哈希／比较剩余开销
- **如实边界（沿用）**：`FRAME_POOL_CAP`＝默认递归上限 1000；`setrecursionlimit` 升到 10000
  的部分照旧逐层分配，常驻量＝程序实际到达过的最大深度（深度 900 峰值 RSS 9.6 MB）
