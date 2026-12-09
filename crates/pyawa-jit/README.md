# `pyawa-jit`

`ADR-006` 的可选加速器。**它不是语义开关，是加速器**：关态（默认）行为与纯解释器
逐字节相同；装态下若机器码守卫失败，整帧交回解释器从 `ip = 0` 重跑，帧上一个字节都没动。

## 边界

- 单向依赖 `pyawa-jit → pyawa-core`；`pyawa-core` 的 `Cargo.toml` 永不出现本 crate
  （`CX-27`）。组合根（`pyawa-runtime` 的 `pyawa` bin）与 `G1` 对拍 harness
  （`pyawa-abi` 的 dev-dependency）负责装配。
- JIT 私有状态（台账、机器码缓存）全部是 crate 内 `thread_local!`，按 `jit_token` 索引
  （`docs/DESIGN-JIT.md` §4.6 方案 A）。
- 机器码只在寄存器／影子局部数组里算，不写 `Frame`、不碰 `Header` 布局（`OM-6`）。

## 开关

| 环境变量 | 作用 |
|---|---|
| `PYAWA_JIT=1` | 装入口（开始计数、判定与编译） |
| `PYAWA_NO_JIT=1` | 优先级最高：不装入口，零 JIT 分配（`G6`） |
| `PYAWA_JIT_TRACE=1` | 把台账打到 `stderr` |

## 第三方依赖与许可

| 依赖 | 版本 | 许可 |
|---|---|---|
| `cranelift`／`cranelift-codegen`／`cranelift-module`／`cranelift-jit`／`cranelift-frontend`／`cranelift-native` | 锁 `0.138.0`（解析到 `0.138.1`） | Apache-2.0 WITH LLVM-exception（宽松，可商用，保留声明） |

只作依赖引入，不复制源码进仓库；`cranelift-*` 只在 `cfg(not(target_arch = "wasm32"))`
下参与构建（`U6`）。**精确版本由入库的 `Cargo.lock` 固定**（当前解析到 `0.138.1`，仍是
`0.138` 线）；升级 Cranelift 必须重跑 §7.2 的全部护栏。

阶段与验收口径见 `docs/DESIGN-JIT.md` §7／§8。
