# NEXT（2026-12-09 · 阶段 0／1／2／3 已落地；JIT v1 只覆盖「含回边的整帧整数」）

- **HEAD**：`3953bdc`（`main`；本轮接在它后面，提交后更新此号）
- **本轮（round 346）＝阶段 3**（`ADR-006`／`DESIGN-JIT` §7／§8）：Cranelift **0.138.0** 整帧整数
  JIT。**`pyawa-core` 零改动**（`T-CX-17`／§4.5 都不动）。
  - **投机整帧 ＋ 零副作用**：机器码只在寄存器／影子数组（`locals` 载荷 ＋ `kinds` 种类字
    `0=int／1=bool／2=未绑定`）里算，**从不写 `Frame`**；守卫失败一律 `return 0` ⇒ `Fallback`
    ⇒ 解释器从 `ip = 0` 原样重跑。两态契约不需要第三态，`G4` 由构造保证。
  - **编译触发（U2 已拍）**：首次进帧即编译，但只对「含回边且码元 ≤512」的 code；白名单在
    `predicate.rs`，**表外整帧拒绝**（调用／属性／容器／异常／生成器都不进）。
  - **预算**：每线程一个惰性 `JITModule`，机器码累计 **8 MB** 后只停止编译、不淘汰（`U5` 仍开）。
  - **台账**：「已编译（整帧 N 次／回落 M 次）｜编译被拒：原因｜拦下：原因」，`PYAWA_JIT_TRACE=1`
    可见；开关不变（`PYAWA_NO_JIT` 压 `PYAWA_JIT`，默认关）。
- **阶段 3 实测（本机，`MS-16` 3.14.4 口径，3 轮中位）**：
  - `loop_sum` **98.7 → 2.1 ns/op**（CPython `4.34× → 0.11×`；自身约 **47×**），门 ≤1.6× **达标**。
  - 其余四项**未覆盖**（整帧拒绝）：`fib26` 9.79→10.87×、`sumr900` 12.69→14.51×、
    `method_call` 9.79→10.35×、`dict_lookup` 6.89→6.91×。开态下每个未覆盖帧的**帧起点**多
    一次台账查找（约 8–11%），本轮未优化；**JIT 默认关，常态读数不受影响**。
  - 几何均值 `8.17× → 4.15×`（只由 `loop_sum` 一项拉动）。门与算法见 `DESIGN-JIT` §6／§6.1(b)。
- **测试**：`pyawa-jit` **19** 项（阶段 2 的 9 ＋ 单测 ＋ 新 `tests/codegen.rs` 9：循环求和／递减
  循环／嵌套 `if`／返回 `bool`／溢出回落任意精度／未绑定局部异常不变／非精确 int 回落／中断
  有界结束／回落后 `ip == 0` 且 locals 不变）。
- **`G1` 双模式**：`pyawa-abi` 只加 `pyawa-jit` 的 **dev-dependency**；语料 harness 在 `pa_create`
  后与 CLI 同款 `install`。`slowcheck` 第 ⑨ 项把「关态／`PYAWA_JIT=1`」两次串进同一命令（不新增
  第 13 项）；`bench_probes.py --jit` 只给 pyawa 子进程设开关。
- **依赖面（`T-CX-17`）**：Cranelift 五件套只写在 `[target.'cfg(not(target_arch = "wasm32"))'.dependencies]`，
  锁 `0.138.0`；核心五 crate 的依赖不变，交付侧仍只有 `pyawa-runtime → pyawa-jit` 一条边
  （许可与版本见 `crates/pyawa-jit/README.md`）。
- **未决（JIT 线）**：U3（给 JIT 开 `#[inline]` 安全 ABI 子集的取舍）、U5（代码缓存 LRU；当前只
  8 MB 停止编译）、U8（阶段 3b 热循环块）。**U2／U4 已关闭**。未覆盖帧的帧起点开销列为候选（非门）。
- **下一步（待授权）**：① **阶段 3b**＝热循环块／U3 内联，冲 `fib26`／`method_call` 的门；
  ② 或先削未覆盖帧的帧起点开销（台账／缓存合并查询）；③ 或停。
- **本机对拍前置（别踩）**：`PYAWA_REFERENCE_PYTHON=$PWD/target/ref-python/bin/python3.14`——
  wrapper 把仓库 `Lib/` 前置后 exec 系统 3.14.6（`MS-16` 钉 3.14.4）；缺它
  `lib_encodings_aliases` 报 `333 vs 341` 是**假差异**。`target/` 被清掉需重建。
- **闸门**：`tests/ci/check.py` **20/20**；`tools/slowcheck.sh --release` **12/12**（墙钟 888 s；
  第 ⑨ 项已含 `G1` 双跑：关态 85.5 s／`PYAWA_JIT=1` 49.5 s，两次都是 5/5）。
- **如实边界（沿用）**：`FRAME_POOL_CAP`＝默认递归上限 1000；`setrecursionlimit` 升到 10000 的
  部分照旧逐层分配，常驻量＝程序实际到达过的最大深度（深度 900 峰值 RSS 9.6 MB）。
