<!--
SPDX-FileCopyrightText: 2026 baitang-bt
SPDX-License-Identifier: MIT OR Apache-2.0
-->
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

wasm32 读不到环境变量 ⇒ 默认**不装**；JS 宿主显式调 `pyawa_wasm_jit_install(state)`
（组合根导出，内部走 `install_forced`）。详见 `docs/DESIGN-JIT.md` §11。

## 两条（wasm 目标下三条）后端

| 目标 | 生成物 | 编译 | 执行 |
|---|---|---|---|
| 非 wasm | Cranelift 机器码 | 进程内 `JITModule`（8 MB 预算） | 直接调函数指针 |
| wasm32（**默认 B**） | **wasm 模块字节**（`wasm_codegen.rs`，`wasm-encoder` 编码；`wasmparser` 校验；WAT 调试工具；可选优化 hook；wasmi/wasm-smith 测试基础设施；native/wasm loop-region 第二层（while/range 1–3 参正步长）；无回边尾调用递归） | 宿主 `WebAssembly.Module`（`\0asm` 识别） | 宿主 `pa_host_jit_run` → `instance.exports.run(locals,kinds,out)` |
| wasm32（`js-source-jit` feature） | 纯 ASCII JS 源码（`js_codegen.rs`） | 宿主 `new Function` | 宿主派发（同上 import） |

三条后端共用同一份谓词（`predicate.rs`）、同一份控制流分析（`analysis.rs`）与同一套影子数组
约定（载荷 ＋ 种类字 `0=int／1=bool／2=未绑定`）。整数面：加减乘、`//`、`%`、位运算、移位、
一元 `-`／`~`／`not`、比较、条件跳转、`COPY`／`SWAP`（`and`/`or` 短路、元组交换）、
只读 `LOAD_GLOBAL`（精确 int 全局；进帧前预解析）、只读 `LOAD_ATTR` 与 `STORE_ATTR`（普通实例字典 int；写缓冲、成功才提交）、尾调用 `CALL`（异常不回落）、纯内建 `len`/`abs`/`min`/`max`（2/3 参）/`int`/`ord`/`bool`/`pow`（2/3 参）/`sum`（1/2 参）/`x.bit_length()`/`x.bit_count()`；通用 `obj.m(args)` 的 tail/discard 调用；精确 str/list/tuple/dict/set `==`/`!=`（递归）与 str/list/tuple 排序、尾部 str/list/tuple 加减/乘、len(a+b)/len(a*b)/len(obj.m())、x=a*b;return x（含 x=a+b;return x）、`for x in list/tuple/range/dict/set`（隐藏下标；int 或借用对象元素）与窄 `for i in range(stop|start,stop[,step])` 改写（运行时符号分支／零值守卫）、只读 `NB_SUBSCR`（精确 list/tuple 的 int；精确 dict 的 str→int）、`STORE_SUBSCR`（精确 list 的 int／精确 dict 的 str/int→int 写缓冲；A 案回落）。**B 用 i64 影子槽**（全宽；溢出/除零/越界移位回落），
A 受 JS 的 `2^53`／int32 限制。wasm 的现成宿主实现在 `js/pyawa-jit.js`（`createJit(wasm).imports`；
按 `\0asm` 魔数分流 A/B）。

## 第三方依赖与许可

| 依赖 | 版本 | 许可 |
|---|---|---|
| `cranelift`／`cranelift-codegen`／`cranelift-module`／`cranelift-jit`／`cranelift-frontend`／`cranelift-native` | 锁 `0.138.0`（解析到 `0.138.1`） | Apache-2.0 WITH LLVM-exception（宽松，可商用，保留声明） |

只作依赖引入，不复制源码进仓库；`cranelift-*` 只在 `cfg(not(target_arch = "wasm32"))`
下参与构建。**精确版本由入库的 `Cargo.lock` 固定**（当前解析到 `0.138.1`，仍是
`0.138` 线）；升级 Cranelift 必须重跑 §7.2 的全部护栏。wasm32 的两条后端**零第三方依赖**
（只用 `std`；宿主侧 JS 库也不依赖任何 npm 包）。

阶段与验收口径见 `docs/DESIGN-JIT.md` §7／§8。
