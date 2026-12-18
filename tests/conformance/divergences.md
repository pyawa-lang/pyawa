<!--
SPDX-FileCopyrightText: 2026 hyhpdyr
SPDX-License-Identifier: MIT OR Apache-2.0
-->
# 已知差异清单（`MS-19` 的落点）

`docs/PLAN-milestones.md` 的 **`MS-19`** 规定：本文件是差异清单的**唯一落点**。
`MS-17` 列出的"必然不同"项**不进本表**（它们压根不参与比对）；本表登记的是
**"会参与比对、但我们已经知道会不同"**的项。

## 为什么必须有它

没有它，差异就只能留在代码注释与提交说明里 —— 那样 harness 无法机械消费，
`MS-10` 的"已知差异"分类也就无从判定，结果是**每次对拍都淹没在假阳性里**。

## 条目格式（**必须**五列齐全）

| 编号 | 差异 | 依据 | 归一规则 | 首次记录 |
|---|---|---|---|---|
| `DIV-n` | 一句话说清"什么和什么不同" | 哪条规格条款或哪个 `DESIGN.md` §13 项 | **harness 可机械实现**的规则 | 提交哈希／参照版本 |

规则：

- **依据必填**：写不出依据的差异，说明它**不是**已知差异，而是 **bug**（`MS-10` 的"新差异"）
- **归一规则必须可实现**：**禁止**"忽略整个 stderr"这类宽泛规则（`MS-19`）
- **`dict` 的迭代序不进本表**：它是**规定序**（3.7+ 为插入序）⇒ **必须**一致
- **`set`／`frozenset` 的迭代序必须进本表**：它**未规定**（依实现哈希布局）⇒ 归一化后比
- 条目**只增不删**：修好后把归一规则改为"已一致"并保留编号（与编号纪律一致）

## 当前条目

> 五列格式（`MS-19`）：编号／差异／依据／归一规则／首次记录。
> `~~ID~~` 是**墓碑**（已修或已移出，`CX-19` 要求保留编号）。

| 编号 | 差异 | 依据 | 归一规则 | 首次记录 |
|---|---|---|---|---|
| `DIV-1` | `set`／`frozenset` 的**迭代序**与参照实现不同 | 迭代序**未规定**（依实现哈希布局）⇒ 本文件规定的必录项 | harness 对 `set`／`frozenset` 的迭代输出**排序后**再比对（或按集合语义比对，不比对顺序） | `425f1a7` · 3.14.4 |
| `DIV-2` | `format(x, 'n')` 的输出与参照实现不同（Pyawa 把 `'n'` 当 `'d'`，不做 locale 分组） | `CM-25`（locale 类差异进差异清单） | harness 把语料里 `'n'` 规格的**期望值**替换为同一对象 `'d'` 规格的结果再比对 | `425f1a7` · 3.14.4 |
| `DIV-8` | `code.co_stacksize` 的**值**与参照实现不同（本层给**保守上界**，参照给精确值） | 规格只说「值栈深度以它为上界、越界必须报错」（`BC-43`）；`SPEC-bytecode.md` §2.4 把它列为**元信息**，**未规定**具体值 | harness 不比对 `co_stacksize` 的值，只比对「被遵守」（`T-BC-14` 的越界报错） | `2395bad` · 3.14.4 |
| `DIV-10` | `signal.signal()` 注册的 handler **永不触发**（记账式、不投递）；`_signal.getsignal` 初值取**记账表**（`SIGINT`→`default_int_handler`、32／33→`None`、其余 `SIG_DFL`），不反映宿主进程继承的信号处置 | `docs/REQUIREMENTS.md`「信号面（2026-11-14）」行（方案 A：不做真实信号投递）／`docs/PLAN-milestones.md` §12.2 | harness 对「注册 handler 后是否被触发」的探针**归一为固定值「不触发」**；对依赖宿主继承处置的 `getsignal`／`signal` 前值探针（如 `SIGPIPE`／`SIGXFSZ` 初值）归一为记账表值（`SIG_DFL`＝0）；其余 `getsignal`／`signal` 返回值照参照比对、不归一 | `9af71464` · 3.14.4 |
| `DIV-11` | **原生递归的两层上限**：默认递归上限对齐参照 **1000**、`setrecursionlimit` **可升**（安全上限 **10000**；参照无此夹）。①「内建→脚本」回调链受 **`PYAWA_NATIVE_DEPTH`** 守卫——**默认 64**，CLI（512 MiB 线程）与对拍 harness（64 MiB 线程）**声明 1000 ⇒ 与参照对齐**，ABI／嵌入／wasm 未声明仍 64；② **round 288（A-0）起**，不经过 `execute` 的内部原生递归（环状/深容器 `==`、深 `hash()`、内建迭代器链）超限 ⇒ **可捕获 `RecursionError`（参照同），不再 abort**（此前 debug/release 都 `stack overflow`）；③ **wasm 不为回调预算背书**：`-zstack-size` 只扩线性内存栈，**扩不了宿主引擎的 wasm 调用栈**——2026-11-28 spike（Node v24.22.1）实测：即使把预算调到 100000＋`setrecursionlimit(10000)`，约 **500–600 层 Python 回调**就 `RangeError: Maximum call stack size exceeded`（trap、不可捕获；2/4/8 MiB 栈同样）；**round 304（E9）＋round 310（E9-key）＋round 312（E9-cmp）实测 A-4 已覆盖路径**（六种 rich compare／用户迭代器＋`map`・`filter`／生成器作迭代器／`repr`・`str` 用户回调／**P5a key 链**：`sorted`／`list.sort`／`min`／`max` 的 key 回调／**P5b 比较链**：`sorted`／`list.sort` 的用户 `__lt__` 递归）在 wasm release 上 **900 层成功、不 trap**（1200 层可捕获 `RecursionError`，实例仍可用），**P3b（`zip`／`islice` 等）／P4b（元素 repr 续点，未纳入 E9）／P5c（print/dict）／coroutine／`min`・`max` 的 extreme 比较 仍未覆盖** ⇒ wasm 保持默认 64，不声明大预算；④ **A-1（round 292）起**，内建容器（list／tuple／dict／set／frozenset）的 `repr` 改为**堆上显式 worklist** ⇒ 内建容器嵌套深度口径＝`recursion_limit`（默认 1000／`setrecursionlimit` 可到 10000），**不再**受宿主声明的原生预算限制；用户 `__repr__` 回调的原生栈仍由 `D1` 守；⑤ **A-2a（round 293）起**，`yield from` 的 **send 向下传**与**委托链深度**已堆化（委托帧走显式 `execute_stack`，不再每层递归 `execute`；深度口径＝`recursion_limit`，ABI／wasm 同样受益）；**A-2b（round 296）起**，`throw`／`close` 的 **PEP 380 链路由**也已堆化（异常沿 `Frame` 的"挂起于 yield from"状态逐层送到最内层、close 从最内层逐层收 `GeneratorExit`；显式循环、每层一次 `execute`，ABI 默认 64 下 200／900 层链不炸）；⑥ **A-4（round 297 P0／298 P1／299 P2／300 P3）起**，`COMPARE_OP` 的**六种 rich compare**（`__eq__`／`__ne__`／`__lt__`／`__le__`／`__gt__`／`__ge__`，含用户×内建／内建×用户／用户子类混合与一次派发）、**用户类实例化**（原生 `__new__` 槽 ＋ 脚本 `__init__`；`__init__` 返回非 None 按参照报 TypeError；自定义元类 `__call__` 按参照派发）与**用户可调用对象 `__call__`**、**用户迭代器协议**（`GET_ITER`／`FOR_ITER`／`next(obj[, default])` 的用户 `__iter__`／`__next__`；`StopIteration` 作耗尽捕获）已走**挂起内核**（用户调用交回同一 `execute_stack` 驱动、深度口径＝`recursion_limit`；ABI 默认预算 64 下六族各 200／900 层、递归 `__init__`／`__call__` 各 200／900 层、用户 `__next__` 递归 200／900 层成功）；**A-3（round 300）并入**：`map`／`filter` 链用**堆上显式 worklist**（900 层不再逐层原生递归，ABI 默认 2 MiB 测试线程成功）；**P3c（round 301）起**：**生成器作迭代器**（`for x in gen`／`next(gen)`）也走委托帧（`DelegateMode::ForIter`／`Next`，ABI 默认 64 下 200／900 层成功，1200 层可捕获）；**P4（round 302）起**：**`repr()`／`str()` 的用户文本 dunder**（`__repr__`／`__str__`，含`str` 无 `__str__` 时回退 `__repr__`）走 `CallCompletion::Text` 挂起（返回值必须为 str，含子类；非 str 按参照 TypeError；ABI 默认 64 下递归链 200／900 层成功）；**P3b（round 303）起**：`zip`／`islice` 并入 `ChainTask` worklist（多输入任务槽、islice 位置回写；ABI 默认 64 下 200／900 层成功、1200 可捕获），`itertools.islice` 负值／非正 step 按参照报错。**P4b（round 305）起**：**A-1 `repr` worklist 的元素用户 `__repr__`** 走 `Suspension.repr_plan` 续点（外层 CALL 直命中 `repr(容器)`／`str(容器)`；跨挂起循环守卫、非 str TypeError、traceback、refcount 按参照；ABI 默认 64 下 list→user→dict 混链 200／900 层成功、1200 可捕获；`PYAWA_NATIVE_DEPTH=2` 下 900 层成功）。**P5a（round 308）起**：**`sorted`／`list.sort`／`min`／`max` 的 key 阶段**逐项走 `NativePlan::Key` 续点（keys 收齐后由 `KeyStore`＋stdlib continuation 完成排序/写回/极值；`list.sort` 的 key 前 length/version 基线保持；ABI 默认 64 下 200／900 层成功、1200 可捕获；`PYAWA_NATIVE_DEPTH=2` 下 900 层成功）；**比较回调仍原生（P5b）**。**P5b（round 311）起**：**`sorted`／`list.sort` 的比较回调**（无 key 的用户 `__lt__`、key 对象比较）走 `NativePlan::Sort` 挂起（显式稳定归并；`reverse` 反向比较保持相等原序；`cmp_to_key` 脚本 `__lt__`）；ABI 64 下 200／900 层成功、1200 可捕获，`PYAWA_NATIVE_DEPTH=2` 下 900 成功；**比较次数/顺序不承诺与 TimSort 一致**。**P3b2（round 316）起**：`zip_longest`／`chain`／`pairwise`／`batched`／`cycle` 纯链与 `takewhile`／`dropwhile`／`filterfalse`／`starmap`／`accumulate` 回调链的 for/next 200／900、1200 可捕获（A/B 两组，混链含 takewhile(starmap)／starmap(accumulate)）；**残留**：`list(it)`／其他原生消费方未接迭代器推进挂起、`accumulate(initial=)` 构造器忽略关键字、P5c（print/dict）、coroutine、`min/max extreme`、`format`。 **P4b（round 318）起**：`format()` 与 f-string `!s`／`!r`／`!a`／`__format__` 的用户脚本回调已挂起（200／900、1200 可捕获）；**仍残留**：`print(obj)`／`str.join`／百分号格式化等其它原生消费者内的文本回调（P5c/后续）、`list(it)`、`accumulate(initial=)`、coroutine、`min/max extreme`。 **P5c（round 320）起**：`print(file=user_obj)` 的 `write` 与 `dict.update(mapping)` 的 `__getitem__` 已挂起（200／900、1200 可捕获）；**残留**：`str.join`／`list.extend` 等其它原生消费者（`list(it)` 同族）、`dict.update` 序列输入仍既有 `advance`、`accumulate(initial=)`、coroutine、`min/max extreme`。 —— **仅这些族**；**用户脚本 `__new__`**、`zip_longest`／`chain`／`takewhile` 等**其余未覆盖的专用迭代器链**、`enumerate` 的**急求值**既有偏差、`format`／f-string `!r`／`!s`／`__format__`、repr 之外的 `__hash__`／有状态内建／container 元素回调仍受 `D1` 预算，**不声称「回调预算全解除」**；wasm 上 A-4 覆盖路径的 900 层验证见 ③／E9（round 304） | `PLAN §12.22` S2／S3；`D1`（round 289，`crates/pyawa-core/src/instance.rs` 的 `native_depth_limit`）；内部守卫 round 288（A-0）；内建容器 repr worklist round 292（A-1）；yield from 委托帧 round 293（A-2a）；throw/close 链路由 round 296（A-2b）；挂起内核 round 297（A-4 P0）／round 298（A-4 P1 比较全族）／round 299（A-4 P2 实例化＋__call__）／round 300（A-4 P3 迭代＋A-3 map/filter worklist）／round 301（A-4 P3c 生成器作迭代器）／round 302（A-4 P4 repr/str 用户回调）／round 303（A-4 P3b zip/islice worklist）／round 304（E9 wasm A-4 深链 900）／round 305（A-4 P4b repr worklist 元素 dunder）／round 307（A-4 P5a key 阶段挂起）／round 311（A-4 P5b sort 比较挂起） | harness **不比对**深度阈值；固定用例断言「CLI／对拍 200 层用户 `__eq__`／`__repr__` 成功、1500 层可捕获 `RecursionError`；ABI 默认 64 下无限回调可捕获不崩；环状容器 `==`／深 `hash()`／迭代器链超限同报可捕获 `RecursionError`」；超 `MAX_SAFE_RECURSION_LIMIT` 如实夹住；内建容器 `repr` 的深度阈值不比对（A-1 后 ABI 不声明预算的宿主也能到 200 层深容器 `repr` 成功）；`yield from` 的 send／深度（A-2a）与 `throw`／`close` 链路由（A-2b）按参照比对；`COMPARE_OP` 的六种 rich compare 链与混合派发按参照比对（A-4 P0/P1）；实例化／`__call__` 的递归链与语义按参照比对（A-4 P2）；迭代协议／`for` 收尾／`next` 默认值与 `map`／`filter` 链按参照比对（A-4 P3）；生成器作迭代器（`for`／`next`）的深度与语义按参照比对（A-4 P3c）；`repr`／`str` 的用户文本回调深度与语义按参照比对（A-4 P4）；`zip`／`islice` 链的深度、惰性与 start/stop/step 语义按参照比对（A-4 P3b）；A-1 容器元素用户 `__repr__` 的跨挂起循环/深度/异常/refcount 按参照比对（A-4 P4b）；`sorted`/`list.sort`/`min`/`max` 的 key 一次/稳定/reverse/异常/改列表/refcount 按参照比对（A-4 P5a）；sort 比较回调的稳定/相等原序/reverse/cmp_to_key/异常/改表/refcount 按参照比对（A-4 P5b）；wasm 的 A-4 覆盖路径按 E9／E9-key／E9-cmp 断言 900 层成功、1200 层可捕获 `RecursionError`（不 trap） | 2026-11-19（S2/S3/S4）；2026-11-28 round 288（A-0）／round 289（D1 收窄）／round 291（wasm spike）／round 292（A-1 repr 堆化）／round 293（A-2a yield from 委托帧）／round 296（A-2b throw/close 链路由）／round 297（A-4 P0 compare 试点）／round 298（A-4 P1 比较全族）／round 299（A-4 P2 实例化＋__call__）／round 300（A-4 P3 迭代＋A-3 worklist）／round 301（A-4 P3c 生成器作迭代器）／round 302（A-4 P4 repr/str 用户回调）／round 303（A-4 P3b zip/islice worklist）／round 304（E9 wasm A-4 深链 900）／round 305（A-4 P4b repr worklist 元素 dunder）／round 307（A-4 P5a key 阶段挂起）／round 311（A-4 P5b sort 比较挂起）；round 319 的 E9 扩展覆盖 P3/P3b 迭代器族链（FilterLike／`starmap`／`accumulate` 及混链，wasm 900 层不 trap） |
| `DIV-15` | **编译期 parser/emitter 的栈预算**：本层用**实际栈用量预算**（`PYAWA_PARSE_STACK`；默认 debug 4 MiB／release 512 KiB，CLI／对拍 harness 声明 64 MiB）；参照用堆上的 parser stack（上限约 5k–8k 层）⇒ **可接受的嵌套深度阈值不同**（本层不再撞穿原生栈；超限报参照同文案的 `MemoryError: Parser stack overflowed - Python source too complex to parse`） | `PLAN §12.22`（round 290）；`PYAWA_PARSE_STACK` | harness 不比对嵌套深度阈值；固定用例断言「10 万层嵌套一元／括号 ⇒ 报 parser 溢出消息且不 abort；5000 层一元可正常编译」 | 2026-11-28（round 290） |

### 已修 / 已移出（留墓碑，`CX-19`：墓碑算定义）

> `MS-19` 的适用范围只收两类：① **参照实现未规定**；② `MS-17` 的**实现观测面**。
> 下表是"**已修**"与"**尚未实现（已移出）**"的留档：前者写修法，后者写去哪、何时修。
> 一律保留 `~~ID~~` 墓碑（`CX-19`：墓碑算定义）。

| 编号 | 差异 | 依据 | 处置（怎么修 / 移到哪、何时修） | 首次记录 |
|---|---|---|---|---|
| `~~DIV-3~~` | 绑定方法的 `repr` 缺**限定名**：Pyawa 给 `<bound method m of …>`，参照给 `<bound method C.m of …>` | `BC-4`（`co_qualname`） | **已修**：① 编译器产出 `co_qualname`（模块 ⇒ `<module>`、模块级 `def f` ⇒ `f`、函数里的函数 ⇒ `f.<locals>.g`；48 段语料与参照逐项对拍）；② `method_repr` 改用它；③ 类体方法的 `C.m` 由**类创建钩子**在建类时补写（换一份 code ＋ 新函数，`tests/classes.rs` 验收） | `425f1a7` · 3.14.4 |
| `~~DIV-4~~` | PEP 695 语法当前阶段不可用（`type X = …`／`def f[T]` 要 `typing.TypeAliasType`／`TypeVar`） | 阶段归属：排在 `Lib/typing` 之后（`SPEC-bytecode.md` §10） | 移入 `PLAN-milestones.md` §9.2（P3-14 的 `typing` 批次）；**修的时间点＝`Lib/typing` 可用时** | `425f1a7` · 3.14.4 |
| `~~DIV-5~~` | 映射模式只认 `dict`（未接映射协议） | `SPEC-bytecode.md` §10 的模式匹配族 | 移入 §9.2：**接映射协议时修**（与 `MATCH_MAPPING`／`MATCH_KEYS` 的协议面同批） | `425f1a7` · 3.14.4 |
| `~~DIV-6~~` | 异常对象的 `__traceback__` 是 `None`（参照给 traceback 对象） | `BC-60` 末条要求 traceback 对象；帧／traceback 的补齐排在后面的族 | 移入 §9.2：**`BC-60` 的 traceback 面落地时修** | `a3d0c27` · 3.14.4 |
| `~~DIV-7~~` | 空元组不是单例：`() is ()` 为假（参照为真） | `OM-23` 新增条款：**空元组必须是单例**（`is` 可观测，与"小整数区间不是实现自由"同一理由） | **已修（本笔）**：`new_tuple` 空表回单例表那一份；`BUILD_TUPLE 0`／`*args` 空收集槽／`tuple()` 全部改走它；验收 `tests/singletons.rs` | `a3d0c27` · 3.14.4 |

> 录入口径：**写不出依据的一律不录**（那是 bug，`MS-10` 的"新差异"）。
> ⚠ **适用范围（`MS-19` 新加的口径）：本表只登记两类**——① **参照实现未规定**的行为差异；
> ② `MS-17` 的**实现观测面**。**"尚未实现"不是差异**：它必须留在
> `PLAN-milestones.md` §9 的待做清单里、**不进语料**，让对拍该红就红；
> **可观察语义**的缺口（如 `() is ()` 的身份、`__traceback__` 的存在性）**必须修**。
> ⇒ **已按此重新分诊（本笔）**：主表只留 `DIV-1`／`DIV-2`／`DIV-8`（三类合法差异；`DIV-8` 是后加的，见其行）；
> `DIV-3` 转**待修**（**后来已修**：编译器产出 `co_qualname`，条目已移入下方墓碑表）；
> `DIV-4`…`DIV-7` 移出到 §9.2 的待做清单（其中 `DIV-7` 已修）。
> `dict` 的迭代序**不在**本表（规定序，必须一致）。

（同一个 `import types` 单独跑**过** ✓、在三路并行的对拍里**报** ✗）⇒ 与**模块加载顺序**相关 ✓ ⇒
头号嫌疑是 `emitter.rs` 里那条**闭包重编**路径（发现自由变量后**再编一次**内层单元 ✓） | `MS-10` 第二类 | 不归一（出现即登记 ✓） | 第 212 轮 |


> `DIV-9` 转**待修**（**后来已修**：导入路径一路的 `SlotOutOfRange`／空 cell／`sys.getfilesystemencoding`／`posix.environ`／`posix.cpu_count`／元类调用判据都清了 ✓ —— `import os` 与 `import posixpath` 现与参照**逐字一致** ✓，条目移入墓碑）。

## 平台条件差异（Windows-only，`MS-19` 口径）

这些条目**只在 Windows 上**表现为差异（Linux 上该语料通过）；依据是平台抽象／实现观测面，不是语义缺口。

| 编号 | 差异 | 依据 | 归一规则 | 首次记录 |
|---|---|---|---|---|
| `DIV-12` | **guest 路径的对外表现**：`os.getcwd()` 给 `/D:/…`（guest 名）、错误文案是 `[Errno 2] …`；Windows 参照给宿主 `D:\…`／`[WinError 2]` | `SPEC-capabilities.md`（`CP-21` guest 路径空间：宿主盘符映射成 `/D:/…`）；`DESIGN.md` §7 平台集中点 | **仅 Windows 登记**：Linux 参照无此差异（该语料在 Linux 通过）；不归一 | 2026-11-18 |
| `DIV-14` | **仅 Windows**：guest 的 `socket.AF_INET6`＝**canonical 10**（POSIX 值），Windows CPython 的 `socket.AF_INET6`＝**23**（Winsock 值）⇒ 打印族常量的探针数值不同；`libc`/`Winsock` 的 23 只在 `pyawa-runtime` provider 内映射，不进 guest／线格式 | `SPEC-capabilities.md` `CP-47`（canonical 族号＝10；Winsock 映射归 provider）；`REQUIREMENTS.md` 的 socket 首片 A5 行；Linux 参照同为 10 ⇒ 仅 Windows 有差 | **仅 Windows 登记**，不逐字节比对族常量数值：语料需要该常量时按 `socket.AF_INET6 == _socket.AF_INET6`（模块内一致）断言；IPv6 的地址**文本**／sockaddr **元组形状**照常比对（`::1`／4 元组）。Linux 参照无此差异 | `2c67f3ab`（＃87 登记）· 3.14.4 |
| `DIV-13` | **Windows 上 `asyncio` 的默认事件循环**：round 281 及以前为 selector/引擎后端；**round 282（P4）起恢复为 Proactor**，与 Windows CPython 相同 ⇒ **已一致**（保留本行历史） | `REQUIREMENTS.md`「脚本可移植性承诺」（跨平台一致 > host 平台默认值）／`DESIGN.md` §14.3；P4 依据 `docs/rounds/spikes/2026-11-22-proactor-dataplane-plan.md` | **已一致**（round 282 起默认 Proactor）；harness 仍不比对默认后端类型，固定用例断言「同一 async 脚本 Linux×Windows 同结果」 | `11da3ba9`（＃83 P4 合并）· 3.14.4 |
