# NEXT（2026-11-21 · alpha 迁移完成；工作流＝main + feat/spike）

- **HEAD**：`a04c6de9`（本笔前；P4b #109 已进 main）· **工作区**：干净
- **主线／分支**：`main`（受保护，PR-only，squash-only；既有 m1–m6/alpha 历史与 tag 未改写）＋ `feat/*`（短命）＋ `spike/*`（永不合并）；见 `docs/WORKFLOW.md`
- **历史**：`archive/pre-alpha-dev` = `cea7e306`；`dev` 已删除（ADR-003）；安全网
  `target/archive/dev-full.bundle`
- **已采用**：portability／frame-stack／windows-platform＋平台补齐／win32-real-semantics／
  wasm E1–E8（见 `docs/migrations/STATUS.md`）
- **已采用（round 282／286）**：Windows CLI asyncio **默认 Proactor**（selector 仅作脚本显式逃生口）＋ **数字 IPv6**（`CP-47`：4 元组 ⇔ 18B wire；DNS／`scope_id`／`flowinfo` 仍不在）
- **已采用（round 292／A-1）**：内建容器 `repr` 改**堆上显式 worklist**（`recursion_limit` 深度口径；ABI／wasm 也能到 1000；输出逐字节不变）
- **已采用（round 305／A-4 P4b）**：A-1 worklist 的**元素用户 `__repr__`** 走 `Suspension.repr_plan` 续点（`repr(容器)`／`str(容器)`；ABI 64 下混链 200／900、1200 可捕获；P4b-1 状态可恢复化＋P4b-2 driver 续跑；`format`／f-string 等嵌套路径仍同步）
- **已采用（round 293／A-2a）**：`yield from` 的 **send 向下传**＋**委托链显式委托帧**（堆上 `execute_stack`，不吃 D1；ABI 200／900 层成功）；`throw`／`close` 链路由见下方 A-2b（round 296）
- **已对齐（round 294／D）**：`next()` 带回 `StopIteration.value`（生成器 `return` 值；`.value`／`args`／子类不丢；`for` 循环与 `send()` 口径不变；A 路线之外的独立旧 bug）
- **已采用（round 295）**：Android／iOS **构建档**（`aarch64-linux-android` staticlib＋cdylib／`aarch64-apple-ios` staticlib；ABI 导出符号检查；CI `移动端构建档` 只跑 main push／dispatch；**运行时未验证**；构建 #96／#98，文档 round 295 补回）
- **已采用（round 296／A-2b）**：`yield from` 的**生成器委托链** PEP 380 `throw`／`close` 链路由（异常送最内层；close 从最内层逐层收 `GeneratorExit`；显式循环，ABI 64 下 200／900 层不炸；三类改前既有残留见 round 296 §6）
- **已采用（round 297／A-4 P0）**：**挂起内核**（用户调用交回同一 `execute_stack` 驱动，`Frame` 续点进 GC roots；S2 延迟目标改按帧）＋ **`COMPARE_OP` 用户 `__eq__` 试点**（ABI 默认预算 64 下 200／900 层 `__eq__` 链成功；其余回调族仍受 D1）
- **已采用（round 298／A-4 P1）**：**六种 rich compare 全族接入挂起内核**（含用户×内建／内建×用户／用户子类；用户 dunder 一次派发，修掉 P0 的"问两次"偏差；ABI 默认预算 64 下六族各 200／900 层链成功；容器元素／dict·set 子类等边界见 round 298 §4）
- **已采用（round 299／A-4 P2）**：**实例化＋用户 `__call__` 接入挂起内核**（`CallCompletion` 完成模式：原生 `__new__` 槽＋脚本 `__init__`、用户可调用对象 `__call__`、自定义元类 `__call__`；递归 `__init__`／`__call__` ABI 64 下 200／900 层成功；`__init__` 返回非 None 按参照报 TypeError；用户脚本 `__new__` 仍嵌套，见 round 299 §4）
- **已采用（round 300／A-4 P3）**：**用户迭代器协议接入挂起内核**（`GET_ITER`／`FOR_ITER`／`next(obj[, default])` 的用户 `__iter__`／`__next__`；`StopIteration` 作耗尽捕获；用户 `__next__` ABI 64 下 200／900 层成功）＋ **A-3 并入**：`map`／`filter` 链用堆上显式 worklist（900 层不再逐层原生递归）；顺带修 `next(缺 __next__)` 的双重释放。余项：生成器作迭代器仍嵌套（P3c）；zip/islice 等其他链仍原生递归（见 round 300 §4）
- **已采用（round 301／A-4 P3c）**：**生成器作为迭代器接入挂起内核**（`for x in gen`／`next(gen)` 的生成器帧作委托帧压进同一 `execute_stack`：`DelegateMode::ForIter`／`Next`；running 守卫、`enter_call` 深度记账、`StopIteration.value`／默认值、PEP479 既有口径；ABI 64 下 200／900 层成功、1200 可捕获；A-2a／A-2b 不回归）
- **已采用（round 302／A-4 P4）**：**`repr`/`str` 用户回调接入挂起内核**（`repr(obj)`／`str(obj)` 的脚本 `__repr__`／`__str__`，含 `str` 回退；返回值必须为 str（含子类），非 str 按参照 TypeError；递归链 ABI 64 下 200／900 层成功；A-1 worklist 不动，list/dict 套深链用户对象 repr 的内部 recur 已挂起）
- **已采用（round 303／A-4 P3b）**：**`zip`／`islice` 并入迭代器链 worklist**（`ChainTask` 多输入任务槽＋islice 位置回写；ABI 64 下 200／900 层成功、1200 可捕获；`itertools.islice` 负值/非正 step 按参照报错；`zip` 惰性/最短耗尽、`islice` 惰性语义对拍通过。`enumerate` 仍是既有急求值偏差；`zip_longest`/`chain` 等其余链仍原生递归）
- **已采用（round 306／A-4 P5a-pre）**：`sorted`／`list.sort` 的**用户比较异常按参照原样上抛**（不再吞成 TypeError）＋ **`list.sort` key/比较阶段改动检测**（长度＋`ListObject.version`，含 append+pop 净零）报 `ValueError: list modified during sort`；顺带修 `sorted(key=脚本)` 的引用泄漏。P5a 挂起仍等 P4b
- **已采用（round 307／fix-compile）**：嵌套括号／嵌套调用解析**线性化**（去指数重解析/实参 AST 复制；200 层 ~0.01s、~12MB；字节码/语义不变）
- **已采用（round 308／A-4 P5a）**：`sorted`／`list.sort`／`min`／`max` 的 **key 阶段**走 `NativePlan::Key` 续点（`KeyStore` 安全原语＋stdlib continuation；比较仍原生＝P5b；ABI 64 下 200／900、1200 可捕获；P5a-pre 异常/version 语义保持）
- **已采用（round 309／A-4 P5b）**：`sorted`／`list.sort` 的**比较回调**走显式稳定归并＋`NativePlan::Sort` 挂起（用户 `__lt__`；reverse 稳定、cmp_to_key 接线；ABI 64 200／900、1200 可捕获；比较次数/顺序不承诺 TimSort）
- **架构决定（2026-11-21）**：ADR-005 accepted；长期目标＝L2 宿主拥有事件循环，L1 event 域为底座，L3 不承诺；详见 `docs/DESIGN-event-source.md`、`PLAN §12.27`。
- **下一步（按序）**：
  0. A 本体后续轮：A-1 ✓（round 292）、A-2a ✓（round 293）、D ✓（round 294）、A-2b ✓（round 296）、**A-4 P0 ✓（round 297）**、**A-4 P1 ✓（round 298）**、**A-4 P2 ✓（round 299）**、**A-4 P3 ✓（round 300）**；**A-4 P3c ✓（round 301）**、**A-4 P4 ✓（round 302）**；**A-4 P3b ✓（round 303）**；**A-4 P4b ✓（round 305）**；**A-4 P5a-pre ✓（round 306）**、**A-4 P5a ✓（round 308，key 阶段挂起）**、**A-4 P5b ✓（round 309，比较挂起）**；余项 **P5c（print/dict）**、**`min`/`max` extreme 比较**、**其余未覆盖专用链（zip_longest／chain／takewhile…）**；
  1. S1 规格 ✓ 草案：`SPEC-capabilities.md` §9.10（`CP-40`…`CP-46`）＋`SPEC-c-abi.md` §15.6（`AB-82`…`AB-87`）；host awaitable 不在 S1（`AB-86`）；
  2. S1.1 规格 ✓ 草案：host awaitable 对象协议（`AB-88`…`AB-91`）；
     S2 Spike C ✓：宿主 loop 驱动含 `await` 的协程五态可行（报告已进 main）；
     下一步 S3：`pa_resume`/`pa_throw` ✓、`event` 域 ✓、`await_fn`/VM await ✓（1.17）；
     `await_cancel_fn` 派发 ✓（INTERRUPT/DESTROY/THROW）；参考宿主 await 场景 ✓
     （`reference_host_loop.c`：正常完成/多次 resume/错误/THROW/INTERRUPT 恢复/DESTROY）；
  3. S3 实现 ✓：additive ABI＋参考宿主（参考 loop 宿主 await 六类场景，＃81）；asyncio 仍为可选 facade；
  4. 发布面：alpha.2/beta tag 与 ABI 冻结评估（§12.18 B3 仍范围外）。
- **已知边界（不承诺）**：完整命名管道 transport（服务端 `AcceptEx` 取消／关闭）、IPv6 的 DNS／`scope_id`／`flowinfo`、
  非 CLI 路径的 `inet_pton`／`inet_ntop`（嵌入仍为如实桩）。
- **硬线**：代码 PR 须 `check.py` 20/20＋`slowcheck` 十二项全绿；CI 必需检查见 WORKFLOW。
