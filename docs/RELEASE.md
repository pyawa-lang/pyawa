<!--
SPDX-FileCopyrightText: 2026 baitang-bt
SPDX-FileCopyrightText: 2026 hyhpdyr
SPDX-License-Identifier: MIT OR Apache-2.0
-->
# alpha 发行说明（v0.1.0-alpha.1）

**本版是 alpha**：功能可供自用宿主接入，但 **ABI 未冻结** —— 后续 alpha 之间仍可能做破坏性变更
（每次都会在 `CHANGELOG.md` 列出）。ABI 的冻结点随**首个稳定发行版**（`AB-81`）。

**范围**：宿主是自己写的宿主——C／C++（`pa.h`）、CPython 经 ctypes、**JS（浏览器，WASM；实验性）**。
**不承诺**第三方跨语言生态，以及本文件"已知限制"里列出的项；稳定版的平台矩阵承诺见
`PLAN-milestones.md` §12.20（Windows）／§12.21（Web）。

## 版本

- 发行版：**v0.1.0-alpha.1**（SemVer pre-release；打 tag 前可改）
- ABI：**1.14**（`SPEC-c-abi`）；指令集：**2**
- 冻结：**未冻结**；冻结随首个稳定发行版（`AB-81`）
- 目标平台：`x86_64-unknown-linux-gnu`（已验证）· `wasm32-unknown-unknown`（**实验性**，浏览器／JS 宿主）·
  `aarch64-linux-android`／`aarch64-apple-ios`（**仅构建档**：staticlib／cdylib；未验证运行时）

## 构建

```bash
tools/cargo.sh build --release                    # CLI：target/release/pyawa
tools/cargo.sh build --release -p pyawa-abi       # 最小 ABI 库（libpyawa_abi.a/.so）
tools/cargo.sh build --release -p pyawa-runtime   # 电池版组合根（含 stdlib/能力域/paL_newstate）

# Web（浏览器，WASM；实验性）：先装目标，再构建库（宿主 bin 不是 wasm 产物）
rustup target add wasm32-unknown-unknown
tools/cargo.sh build --workspace --lib --target wasm32-unknown-unknown --release

# Windows x86_64（W1 最小构建；MSVC 工具链）——libs ＋ bins 可编译（能力域 provider 属 W3–W5）
cargo build --workspace

# 移动端库（PLAN §12.26 P2；**仅构建档**，未验证运行时；不签名、不打包）：
#   iOS（macOS ＋ Xcode）          ⇒ target/aarch64-apple-ios/release/libpyawa_{abi,runtime}.a（**只出 staticlib**）
#   Android（Linux ＋ Android NDK）⇒ target/aarch64-linux-android/release/libpyawa_{abi,runtime}.a（＋cdylib `.so`）
tools/ci/mobile_build.sh ios       # 交叉构建 staticlib ＋ llvm-nm 导出符号检查
tools/ci/mobile_build.sh android   # 自动探测 NDK／linker；staticlib＋cdylib ＋ 同上检查
```

## 集成（宿主三步）

1. `#include "pa.h"` —— **唯一入口头**（它 include 了 `pa_capabilities.h`）。
2. 建实例：电池版 `paL_newstate()`；或最小 ABI `pa_create(&host, &state)`（`PA_ABI_SIZE`／`PA_ABI_VERSION` 协商）。
3. 注册宿主函数／类型（`pa_register`；`pa_newtype` ＋ `pa_set_object_ops`），再 `pa_exec_string` 执行。

完整示例见 `docs/REFERENCE-HOST.md`（七项演示），由 `tests/ci/t_ref_host.py` **真编译真运行**验收。

### Web（浏览器，WASM）宿主（实验性）

**移动端浏览器／WebView 的唯一推荐加载方式**是「很小的 JS 宿主 + 旁边那份独立的
`pyawa_runtime.wasm`」。官方壳在 `examples/browser/`：`copy-wasm.sh` 把 release wasm 和
`crates/pyawa-jit/js/pyawa-jit.js` **原样复制**到 HTML 旁边（这两份副本不入库）。HTML／JS
源码里不得出现 wasm 的字节或 Base64。原生 iOS／Android 不走这条，仍用上面的 staticlib／cdylib，
不要把 `.a`／`.so` 塞进 HTML。

1. `http`／`https`：`WebAssembly.instantiateStreaming(fetch("pyawa_runtime.wasm"), imports)`。
   失败（常见原因是静态服务把 `.wasm` 标成 `application/octet-stream`）再 `fetch` 成
   `ArrayBuffer`，然后 `WebAssembly.instantiate`。
2. `file://`，或上一步 fetch 失败：停在文件选择。用户选中旁边的 `pyawa_runtime.wasm` 后用
   `file.arrayBuffer()` 再 compile。iPhone「文件」打开本地 HTML 时，相对路径 `fetch` 会被系统拒绝，
   不能只写相对路径。
3. **禁止** `fetch("data:...")`，也禁止把几 MB 的 wasm Base64 写进 HTML／JS。WebKit 会逐字符扫描
   这段文本，页面会卡十几分钟；病态的是嵌入方式，不是解释器。

接入步骤：

1. 按上面的"构建"产出 `target/wasm32-unknown-unknown/release/pyawa_runtime.wasm`。
2. JS 侧 instantiate，并提供 import 模块 **`pyawa_host`** 的 7 条函数：`pa_host_slot_call(slot, state)`
   （宿主函数回调）＋ `clock_now_ns()`／`clock_monotonic_ns()`／`clock_sleep_ns(ns)`（JS 提供的时钟）＋
   `fs_write(handle, ptr, len)`（标准流写）＋ `pa_host_jit_compile(token, src_ptr, src_len, nlocals)`／
   `pa_host_jit_run(token, locals_ptr, kinds_ptr, out_ptr)`（**JIT**，见下）。
   协议与槽位表见 `crates/pyawa-runtime/src/wasm_bridge.rs`（`PLAN §12.21` E2／E4）；
   JIT 的现成宿主实现是 `crates/pyawa-jit/js/pyawa-jit.js`（`createJit(wasm).imports`）。
3. 建实例：电池版 `paL_newstate()`，或最小 ABI `pa_create(&host, &state)`——wasm32 上 `pa_host`
   是 **12 字节**（32 位 `usize`），JS 侧按 32 位布局填写。
4. 注册宿主函数：`pa_register` 的 `pa_host_fn` 传 **`pyawa_wasm_trampoline(slot)` 的返回值**（wasm 函数表
   索引；JS 造不出 C 函数指针），签名用 `pyawa_wasm_sig_basic(nparams)`。
5. **JIT（可选，`DESIGN-JIT` §11）**：`pyawa_wasm_jit_install(state)` 显式装入口（返回 `0` 成功；
   默认不装）。之后含回边的整帧整数循环交给 JS 函数跑；任何守卫失败（溢出／超 `2^53`／未绑定
   局部／中断）都回落解释器，语义与关态逐字节相同。宿主拒绝编译（如 CSP 无 `unsafe-eval`）时
   自动退化为纯解释器。
6. 可执行样例（也是 E1–E5 的验收）：`tests/wasm/e2_host_function.js`／`e3_abi_surface.js`／
   `e4_js_clock.js`／`e5_smoke.js`；JIT 的验收是 `tests/wasm/e10_js_jit.js`。浏览器壳（只载入、
   不重做探针页）是 `examples/browser/index.html`。

## 支持矩阵（如实）

| 项 | 状态 |
|---|---|
| 平台 | **Linux x86_64（已验证）**；**Web／浏览器（`wasm32-unknown-unknown`，实验性）**：E1–E8 库嵌入档已进 main（`4f9490cc`／`a8d6ad8a`），E8 子集同结果；**Windows x86_64：W1–W6＋原生 CLI（§12.23）＋runtime 运行矩阵（必需）＋§12.24 真实语义＋平台面补齐**——CI `windows` job **全绿**；**Windows CLI asyncio**：**默认 Proactor**（`P4`，round 282；P1–P3 数据面已进 main）＋ CI `asyncio.run` 冒烟；嵌入 API 不自动设策略（宿主自设）；**脚本可移植性（Linux×Windows）**：24/24 一致（main `7d1b0f0e`）。内存口径＝Windows 不做 memcheck |
| 宿主语言 | C／C++（`pa.h`，含异步宿主驱动：`pa_resume`／`event`／host awaitable）；CPython 经 ctypes（已验证）；**JS（WASM，实验性）** |
| 移动端（Android／iOS） | **仅「可构建」档**（`PLAN §12.26` P2；构建 #96／#98，文档 round 295）：交叉编译产出 `libpyawa_abi.a`／`libpyawa_runtime.a` 且 ABI 导出符号齐全（iOS **只出 staticlib**；Android 另出 cdylib `.so`）；CI job `移动端构建档`，只跑 main push／workflow_dispatch；**未**在真机／模拟器运行、**未**接移动端能力层、**未**做 App 集成／签名／打包；iOS 的 cdylib／运行档如实未接（见已知限制） |
| ABI | **1.18**，**alpha 期未冻结**（1.15 `pa_resume`/`pa_throw`；1.16 `event` 域；1.17 host awaitable；1.18 `pa_clear_interrupt`） |
| 指令集 | 2 |

## 已知限制（本版不承诺）

- `pa_exec_file`／`paL_dofile` **需要 `fs` provider**：电池版 `paL_newstate` 自带；最小 ABI 产物需宿主注册 `fs`，否则如实 `PA_ERR_NOTIMPLEMENTED`。
- `paL_where` 是**尽力口径**（当前帧/`f_back` 的 `code:line`），**只提供 `code:line` 视图**（traceback 数据面见 `OM-42`，链语义见 `BC-60`／`T-BC-22`；完整 `traceback` 模块面不在本版）；`paL_errorf` 仅为 C 头内联格式化（不新增导出符号）；`paL_requiref` 依赖模块系统（无模块表的裸实例如实未提供）。
- 能力域：仅 `fs`／`clock`／`net` 三域有 C 布局；其余 6 域调用时"未实现"（`CP-2`／`CP-3`）。
- buffer 面只到"一次性写回"（`pa_writetobytes`）；无 `memoryview`、无长期可写视图、无多维 buffer。
- **Web（浏览器，WASM）的限制（如实）**：① **无 fs 读／无 net**——浏览器没有文件读取／网络能力；P1 的 fs 只提供**宿主 stdout 写**
  （`fs_write` handles 1／2），`open()` 等调用时如实报"未实现"（`CP-2`）；② **单线程**：没有 wasm 线程，
  CLI／LSP 不是 wasm 产物（wasm 侧只出库）；③ `clock` 由 JS 宿主提供（`now_ns`／`monotonic_ns`／
  `sleep_ns`），**日历／时区三槽未接** ⇒ `localtime`／`strftime`／`mktime` 如实未实现；④ `random`
  的种子在 wasm 上退化为**进程内计数器**（不是熵源）；⑤ wasm32 强制 `panic=abort` ⇒ ABI 的
  `catch_unwind` 兜底**失效**（Rust panic ＝ trap，不可恢复）；⑥ 纯 Python `Lib/` 的 `import` 依赖
  `fs` ⇒ **浏览器内不可用**（内置 C 层模块可用）；⑦ `sys.platform` 仍报 `"linux"`（未按目标改写）；
  ⑧ **wasm 的原生递归深度受宿主引擎限制**：脚本→脚本递归走显式帧栈（可 1000），但「内建回调
  → 脚本」仍靠 Rust 递归；`-zstack-size` 只扩线性内存栈，**扩不了宿主引擎的 wasm 调用栈** ⇒
  实测（Node v24.22.1）约 500–600 层 Python 回调即 `RangeError` trap（不可捕获）⇒ wasm 保持
  `PYAWA_NATIVE_DEPTH` 默认 64（详见 `DIV-11`）。**A-4（round 304，E9）＋P5a key 链（round 310，E9-key）＋P5b 比较链（round 312，E9-cmp）＋
  P3/P3b 迭代器族链（round 317，E9-iter）起**：A-4 已覆盖的路径（六种 rich compare／用户迭代器＋
  `map`・`filter`／生成器作迭代器／`repr`・`str` 用户回调／**`sorted`・`list.sort`・`min`・`max`
  的 key 回调**／**`sorted`・`list.sort` 的用户 `__lt__` 比较**／**`takewhile`・`dropwhile`・
  `filterfalse`・`starmap`・`accumulate` 及其混链**）已改走堆上挂起内核，wasm release 实测
  **900 层成功、不 trap**（1200 层可捕获 `RecursionError`）；
  **仍受限**：P4b（内建容器元素 `__repr__` 续点，未纳入 E9）、P5c（`print(file=)`／
  `dict.update` 等）、`list(it)` 等**原生消费方**、`min`・`max` 的 **extreme 比较**、
  `coroutine`／`await`、`format`／f-string、用户脚本 `__new__` 等**未覆盖**路径仍可能
  撞宿主调用栈；⑨ wasm32 的 `usize` 是 32 位 ⇒ ABI 值线格式按 **wasm32 布局**（`pa_host` **12 字节**），JS 侧不得
  按 64 位宿主布局读写；⑩ **JIT 默认不装**：wasm 读不到环境变量，须 JS 显式调 `pyawa_wasm_jit_install(state)`；默认 wasm 后端是 **wasm-to-wasm**（生成 wasm 模块、宿主 `WebAssembly.Module` 编译），只需 wasm 编译许可，严格 CSP 下仍可用；A 案（JS 源码 ＋ `new Function`）在 `js-source-jit` feature 后，需要 `unsafe-eval`。B 的整数是 **i64 全宽**；溢出／除零／越界移位／未绑定局部回落解释器；回边**不**轮询中断（wasm 单线程，进帧前查一次即可），详见 `DESIGN-JIT` §11。
- **Windows 上不做 memcheck（W6 口径）**：Windows 无 valgrind，Rust 1.98 stable 也无可用 ASan ⛔
  工具链 ⇒ 内存错误闸门仍以 **Linux `slowcheck`／valgrind** 为准；Windows CI job 只做**功能测试**
  （构建／provider／core＋lsp／参考宿主），**不声称内存验证**。
- **移动端（Android／iOS）只到「可构建」档（`PLAN §12.26` P2；构建 #96／#98，文档 round 295）**：如实边界是
  ① **未在真机／模拟器运行**（无运行时验收）⇒ 移动端的 `fs`／`net`／`clock` 真实 provider、`Lib/`
  导入与能力语义**均未验证**；② ABI 冒烟**仅符号级**（`llvm-nm` 查 `paL_newstate` 等导出符号），
  不做宿主链接／执行冒烟；③ iOS **不签名、不打包**，Android 不做 APK／App 集成；④ 该 CI job
  只在 **main push／workflow_dispatch** 跑，且**不是**必需检查；⑤ 导出符号集与桌面档**同一份**
  源码（无 `target_os` 分支增删导出），但移动端目标上的真实链接面未在 CI 之外验证；
  ⑥ **iOS 只出 staticlib、cdylib 未接**：`pyawa-runtime` 的 unix 平台点仍声明 glibc／musl 的
  `__errno_location`（Darwin 是 `__error`）⇒ iOS 上 cdylib 链接缺该符号（构建脚本对 iOS
  去掉 `cdylib` crate-type），且 staticlib 里 `fs` 的 `utime` 族／`clock` 的 `localtime`·`mktime`
  路径带**未解析符号** ⇒ 这些能力在 iOS 运行档如实未接（Android 的 bionic 有
  `__errno_location`，cdylib 正常）。
- Windows：**W1–W6 已完成** ＋ 原生 CLI（§12.23）＋ runtime 必需矩阵 ＋ `winreg` 真实语义首批
  ＋ `_winapi`/`_overlapped` 最小真实语义 ＋ **平台面补齐第一批**（`clock` 日历三槽、`fs.pipe`、
  `net.socketpair`、`dev`/`ino` 真值，§12.20 W2–W4）。conformance 在 Windows **是必需步骤且绿**
  （408 例、0 新差异；`DIV-12`＝guest 路径表现）。**已接**：`_overlapped` 数据面（P1 文件/pipe→P2 socket→P3 subprocess）与 Windows CLI asyncio **默认 Proactor**（`P4`，round 282）＋ Windows CLI asyncio 的**数字 IPv6**（`::1` 回环：4 元组地址线／18B 线格式；`P5`／`R3`，round 286；`DIV-14`＝`AF_INET6` canonical 10 与 Windows 参照 23 的常量差异）；
  **仍如实边界**：IPv6 只接**数字**地址（`::1` 等；DNS／`getaddrinfo` 名字解析仍不在 v1，`CP-47`／`A2`）、sockaddr 不带 `scope_id`／`flowinfo`（link-local 与 scope 另立条款；传入非 0 如实 `OSError`）；`inet_pton`／`inet_ntop` 的真实实现只在 Windows CLI（嵌入／非 CLI 路径仍是如实桩）；`_overlapped.ConnectPipe`（客户端接线）与 `OSError.winerror` 默认属性已补（round 284），但**完整命名管道 transport（服务端 accept／取消／关闭）未承诺**；`errno` 数值表仍由 Linux
  探测生成；`ntpath` 的 `splitroot`/`normpath` 盘符语义有差；`symlink` 需特权；Windows 不做 memcheck。
- **脚本可移植性（生死线）**：可移植子集内脚本无修改、可观测行为一致；平台查询如实回答；后端
  选型不属于脚本契约。承诺目标含 Linux/Windows（运行档）、wasm/Android/iOS（库嵌入，分阶段
  验收）；验收门与阶段见 `PLAN §12.26`；偏离一律登记 `DIV-`。
- **宿主事件循环（ADR-005，S 系列）**：宿主可用 `event` 能力域＋`pa_resume`/`pa_throw`＋
  host awaitable 驱动脚本协程；参考 C 宿主 `examples/reference_host_async.c`。**不承诺** L3
  （宿主 loop 上完整 asyncio）；CLI asyncio 仍走 Pyawa 循环（模式 B）。

## 验证证据

- 闸门 `tests/ci/check.py` **20/20**；`tools/slowcheck.sh --release` 十二项。
- 新 ABI 路径（`AB-73`…`AB-80`）valgrind **0 错误**；参考宿主七项演示绿。
- 布局一致性机检 `tests/ci/check_capability_layout.py` **PASS**（C↔Rust 56 行）。
- **Web（WASM）**：E1–E8 已进 main：`e2_host_function.js`／`e3_abi_surface.js`（ABI 面与错误码）／
  `e4_js_clock.js`（JS clock；fs 只提供宿主 stdout 写）／`e5_smoke.js`（纯计算＋协议派发）／
  `e6_recursion.js`（显式帧栈深递归）／`e7_embedding.js`（多实例／宿主函数／stdout）／
  `e8_portability.js`（可移植子集，10/10 与 native 一致；CI `portability-compare` 的 Linux×WASM 步骤）。
  asyncio-on-wasm 仅报告、不承诺（`ADR-002`）。
- **Windows（W1）**：本机交叉 `cargo check --workspace --target x86_64-pc-windows-msvc` **通过**
  （仅 type-check，不链接／不运行）；CI `windows` job 已接线（`cargo build --workspace` ＋
  `check.py`；`M3-COVERAGE` 显式 SKIP，原因见 `PLAN` §12.20 W1），GitHub runner 待首次实跑。
- **移动端构建档（`PLAN §12.26` P2；构建 #96／#98，文档 round 295 补回）**：本机交叉验证
  `aarch64-apple-ios`／`aarch64-linux-android`——`cargo build --release --lib` 产出 `libpyawa_abi.a`／
  `libpyawa_runtime.a`（Android 另出 cdylib；iOS 只出 staticlib），`llvm-nm` 在 staticlib 里查到
  `paL_newstate`／`pa_create`／`pa_destroy`／`pa_exec_string`／`pa_getglobal`／`pa_tointeger`／
  `pa_tostring`／`pa_errmsg`；CI 实跑：验证期 PR 临时放行 run `46137598584` 两格绿（iOS staticlib
  27,809,824 B／runtime 44,162,352 B，符号全 ✓；Android 同），**#98 起触发恢复为只在
  main push／workflow_dispatch 跑**（该 job 不是必需检查）。
