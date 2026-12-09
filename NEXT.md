# NEXT（2026-12-09 · 阶段 0／1／2 已落地；U1 已拍板，门重定为 ≤8×）

- **HEAD**：`f3a22f4`（`main`；本轮接在它后面，提交后更新此号）
- **本轮（round 345）＝阶段 2**（`ADR-006`／`DESIGN-JIT` §8）：新建 `crates/pyawa-jit/`，
  **只做热点计数与 §4.4 的谓词判定，不生成任何机器码**（入口恒 `Fallback`）。
  - 台账＝crate 内 `thread_local!`（§4.6 方案 A，`jit_token` 索引）；关态一次都不建（`G6`）。
  - 开关：`PYAWA_JIT=1` 装；`PYAWA_NO_JIT=1` **压过它**；`PYAWA_JIT_TRACE=1` 才打台账到
    `stderr`（`U7`：不进仓库、不污染被测程序 stdout）。
  - core 唯一改动：`run_frame` **帧起点**问一次（`ip == 0` 且未挂起）；`Compiled` 与解释器
    自己跑完 `RETURN_VALUE` 走**同一条**收编路径。关态只多一次 `Cell::get()`（`G9`）。
  - 组合根装配在 `pyawa-runtime` bin（`cfg(not(wasm32))` 依赖边，`U6`）。
- **阶段 2 实测（`/tmp/jit_smoke.py`：`bump` 3 次调用、`main`/`<module>` 各 1 帧）**：台账
  `bump executed 3（可编译）`、`main`／`<module>` 各 `executed 0（拦下：含 CALL…）`——与手数
  一致；开/关态程序输出都是 `3`。`PYAWA_NO_JIT=1` 时台账为零。
- **测试**：`pyawa-jit` 10 项（1 单测：`NO_JIT` 压 `JIT`；9 集成：可编译计数、`CALL`／异常表／
  生成器位／`RAISE_VARARGS` 各拦下、装/不装结果一致、报告格式、`clear` 不回收令牌、入口恒
  `Fallback`）＋ `pyawa-core` `jit_seam` 4 项（新增「`Compiled` 被采纳」）。
- **性能读数（仍是 round 343 的口径，本轮不涉及）**：`fib26` 9.38×、`sumr900` 11.49×、
  `loop_sum` 4.36×、`method_call` 9.44×、`dict_lookup` **6.81×（门 ≤8× ✓）**、几何 7.87×。
  门与算法见 `DESIGN-JIT` §6／§6.1(b)（`ADR-007`），本页不重述数字口径。
- **本轮改了 `Cargo.toml` 的依赖注释**：新增第五条边 `pyawa-jit → pyawa-core`（单向、零第三方
  依赖）；core 的 `Cargo.toml` 仍不出现 JIT（`CX-27` 不动）。
- **未决（JIT 线）**：**U2 热点阈值 N**（阶段 2 不需要，阶段 3 编译前必须拍）、U3 内联 ABI、
  U4 Cranelift 版本、U5 代码缓存上限、U6 wasm（依赖边已按「不编译」写好）、U7 trace（已按
  「只环境变量输出」落地）、U8 阶段 3b。**U1 已关闭**（`ADR-007`）。
- **下一步（待授权）**：① **阶段 3**＝Cranelift 真生成代码（整帧、无调用、无异常的整数循环；
  需先拍 U2／U4，且会碰可执行内存与 §5 的 `G1`–`G9` 全套）；② 或先补阶段 2 的 trace 口径
  （按偏移的逐帧明细）；③ 或停。
- **本机对拍前置（别踩）**：`PYAWA_REFERENCE_PYTHON=$PWD/target/ref-python/bin/python3.14`
  —— wrapper 把仓库 `Lib/` 前置后 exec 系统 3.14.6（`MS-16` 钉 3.14.4）；缺它
  `lib_encodings_aliases` 报 `333 vs 341` 是**假差异**。`target/` 被清掉需重建。
- **闸门**：`tests/ci/check.py` **20/20**；`tools/slowcheck.sh --release` **12/12**（2044 s）；
  另以 `PYAWA_JIT=1` 跑整套 conformance（`G1` 的双模式证据）：5/5 绿、417 条无新差异。
- **如实边界（沿用）**：`FRAME_POOL_CAP`＝默认递归上限 1000；`setrecursionlimit` 升到 10000
  的部分照旧逐层分配，常驻量＝程序实际到达过的最大深度（深度 900 峰值 RSS 9.6 MB）。
