<!--
SPDX-FileCopyrightText: 2026 hyhpdyr
SPDX-License-Identifier: MIT OR Apache-2.0
-->
# SPEC — 能力层接口

> 规范性文件 · 状态：M1 前置规格 v0
> 读者：实现能力接口、宿主 provider 与 VM 侧适配层的开发者
> **冲突时的优先级**：`REQUIREMENTS.md`（决策）> 本文件（执行细则）> `DESIGN.md`（架构论证）
> 依赖：`SPEC-object-model.md`（实例、引用计数、宿主对象）

规范用语：**必须** / **禁止** / **建议** / **可选**。硬约束编号 **`CP-n`**，验收测试可直接引用编号。

---

## 1. 范围与依赖

本文件规定**能力层的接口形状**：域如何切分、每域有哪些槽位、句柄生命周期、哪些调用可异步化与如何取消、以及"未实现"如何表达。

**不**规定（明确划界，避免重复与漂移）：

| 内容 | 去处 |
|---|---|
| 为什么"权威在 provider、判定在 VM"（论证） | `DESIGN.md` §7 |
| 能力接口 vtable **如何注册**、错误码编码、跨 ABI 句柄的借用／转移、版本字段与冻结时机 | `SPEC-c-abi.md` |
| 对象头、引用计数协议、宿主对象的表示与 `traverse` | `SPEC-object-model.md` |
| 各 C 模块从 Python 看到的 API 与语义（含机器错误映射到哪个异常类） | `SPEC-c-modules.md` |
| 指令集、帧、编译管线 | `SPEC-bytecode.md` |
| 模式开关、import 钩子、`.pyac` | `SPEC-imports-and-modes.md` |
| 渐进类型的相容关系与边界检查 | `SPEC-type-system.md` |

依赖方向：本文件依赖 `DESIGN.md` §7 与 `REQUIREMENTS.md` 的能力相关决策；`SPEC-c-abi.md`、`SPEC-c-modules.md`、`SPEC-object-model.md` 只引用本文件的 `CP-` 编号。

**槽位归属**：能力函数的集合与编号**唯一归本文件**（`SPEC-INDEX.md` §4）。别处需要新槽位时，**必须**先在本文件领一个 `CP-n` 并写明语义，**禁止**在别处自行定义能力函数。

---

## 2. 上游硬契约（**这一节不是设计，是逐字同步 `Lib/` 推导出的义务**）

`Lib/` 逐字同步、**禁止本地修改**（`DESIGN.md` §9、`REQUIREMENTS.md` 标准库行）⇒ 能力层不是"随便定一层内部接口"，它必须能承载上游纯 Python 模块对 C 层的要求。对本文件的义务：

| 对本层的义务 | 来源 |
|---|---|
| 能力句柄**禁止**泄漏到 Python 层：Python 侧只允许整数 `fd`，且 `fd` 语义下的既有写法必须全部成立 | `DESIGN.md` §2 |
| 错误**必须**是机器错误形状（可还原 `errno`），且与"未实现"分属两类（CP-5／CP-6） | `DESIGN.md` §2、§7 原则 4 |
| provider **必须**能填满 `stat` 一类结构所需的字段 | `DESIGN.md` §7.3、§9 |
| 路径语义**必须**能还原 POSIX；解析责任在本层（CP-21…CP-23） | `DESIGN.md` §7.4 |
| 九域**必须**齐全（`event` 为 S3 追加可选域）；缺域只在**调用时**报"未实现"，**禁止**表现为 import 失败 | `DESIGN.md` §7、§9 |

---

## 3. 术语

- **域（domain）**：一组同类外部权威；九域＋`event`（S3 追加，见 `DESIGN.md` §7.3）。
- **provider**：宿主（或独立运行时）对某个域的 vtable 实现。
- **能力对象**：provider 给出的**不透明句柄**；凭据即能力，没有全局命名空间（`DESIGN.md` §7.1）。
- **根能力**：受限 provider 交给实例的那个目录／资源能力；绝对路径相对它解析。
- **实例能力表**：每实例一张 `fd → 能力对象` 表；`fd` 就是它的下标（`DESIGN.md` §7.1）。
- **槽位**：vtable 里的一个函数位；为 null 即该操作未实现（CP-3）。
- **取消令牌**：请求取消一个在途调用的凭据（CP-26）。

---

## 4. 域的切分

| 域 | vtable（建议名） | 对应 C 层模块（`DESIGN.md` §7.3） | 异步分类（建议值，仍须按 CP-25 显式声明） |
|---|---|---|---|
| `fs` | `CpFsVtable` | `posix`、`_io` | 可异步化 |
| `net` | `CpNetVtable` | `_socket`、`select` | 可异步化 |
| `proc` | `CpProcVtable` | `posix`（fork/exec）、`_signal` | 可异步化 |
| `clock` | `CpClockVtable` | `time` | 可异步化 |
| `random` | `CpRandomVtable` | `_random`、`os.urandom` | 可异步化 |
| `env` | `CpEnvVtable` | `posix`（`getenv`/`getpid`/`getuid`） | 可异步化 |
| `tty` | `CpTtyVtable` | `termios`、`readline`、`_curses` | 可异步化 |
| `locale` | `CpLocaleVtable` | `_locale`、`_codecs*`、`unicodedata` | 可异步化 |
| `ipc` | `CpIpcVtable` | `_thread`、`mmap`、`_posixshmem` | **不可异步化**（`_thread` 触碰 VM 对象；按 `CP-37` **禁止**域内混合——若将来 `mmap`／`_posixshmem` 需要异步，**拆域**成 `shm`，而不是引入槽位级分类） |
| `event` | `CpEventVtable` | **S3 已落地（`PA_ABI_MINOR` 16）**：宿主事件源（宿主循环的 readiness/定时/取消） | 可异步化（宿主侧等待；`CP-44`） |

- **CP-1** 域集合**必须**与 `DESIGN.md` §7.3 一一对应；`event` 为 S3 追加域（`PA_DOMAIN_EVENT`=9，
  `CP-40`），随 `PA_ABI_MINOR` 16 落地。新增域**必须**同时升接口版本（CP-30）。
- **CP-2** 某域 vtable 指针为 null ⇒ 该域**整域未实现**：调用报"未实现"（CP-5），**禁止**在创建实例时拒绝。
- **CP-3** 域内单个槽位为 null ⇒ 只有该操作未实现，同域其余槽位不受影响；**禁止**用"创建期扫描并拒绝"替代调用时判定。

---

## 5. 通用调用契约

- **CP-4** 所有外部世界访问**必须**经能力调用。VM 核心与接口 crate **禁止**依赖 `std::fs`／`std::net`／libc，**禁止**出现 `#[cfg(target_os)]`（约束见 `CX-4`）。
- **CP-5** "未实现"的表达：每次调用**必须**返回三种结果之一——**成功**、**机器错误**、**未实现**。**禁止**把"未实现"编码成某个 `errno`，也**禁止**与机器错误共用一条通道（那正是 `DESIGN.md` §2 要求分清的两件事）。
- **CP-6** **无权限语义**：宿主若要拒绝，**必须**返回真实机器错误（`PermissionError`／`FileNotFoundError` 一类），**禁止**发明"权限不足"这一类别（`DESIGN.md` §7 原则 4）。
- **CP-7** **权威在 provider、判定在 VM**：路径规范化、句柄有效性校验**必须**在 VM 侧完成；provider 只回答"这个能力对象被允许做什么"（`DESIGN.md` §7 原则 1）。
- **CP-8** 预算与内存记账**禁止**进入能力接口（`OM-3`）：接口**禁止**出现预算参数、额度查询或"是否超限"的返回。
- **CP-9** 调用**必须**是同步的；"可中断"由 CP-26 的取消令牌实现，**禁止**把接口改成异步回调式（`REQUIREMENTS.md` 能力调用模型行）。
- **CP-37** **异步分类的粒度是"域"**（`§13-4` 已决）：取值**只有二值**——**可异步化**与
  **不可异步化**；**禁止**同一域内混合。若某域的槽位需要不同的可异步性，**必须拆域**
  （各自一个 vtable），**禁止**引入槽位级分类。拆域属能力域集合的变更，**必须**同步更新 §7.2 的域表。
- **CP-38** **`socketpair` 槽**（`P3-29` 首片；**2026-10-18 用户拍板 A1**）：`socketpair(family, type, proto)` **必须**
  返回**一对** socket 能力；**无地址**（local-only）⇒ **不适用** §9.2 的地址线格式；`fd` 语义同 `CP-31`
  （`fd` ＝ 实例能力表下标 ✓）；按 `CP-37` 属 **`net` 域**（可异步化 ✓）。**注意**：这是对 `CpNetVtable` 的**加槽** ⇒
  接口版本**必须**随之升（`CP-30`；ABI 尚未发布 ⇒ 依 `AB-44` 现在加槽成本最低 ✓）。
- **CP-39** **`sockaddr` 的 v1 地址线格式**（**用户拍板 A3**）：`sockaddr` 走 §9.2 的"地址族编号 ＋ 裸字节"——
  **IPv4 ＝ 4 字节地址 ＋ 2 字节端口，大端**；**v1 只支持 `AF_INET` 与 `AF_UNIX`**（`AF_UNIX` 路径按 `CP-21`
  的根能力解析 ✓）；IPv6 及其它族**不在 v1**。**`getaddrinfo`／DNS 不在 v1**（**A2 推迟** ✓）：v1 只接受
  **数字地址**。（IPv6 扩展见 `CP-47`；其余不变）
- **CP-47** **IPv6 `sockaddr` 的 v1.1 线格式**（**用户拍板 A5**；`P5`）：在 `CP-39` 的"地址族编号 ＋
  裸字节"上**只扩一族**——canonical（guest／线格式）族号取 POSIX 的 **`AF_INET6`＝10**；**IPv6 ＝
  16 字节地址（网络序原样）＋ 2 字节端口，大端**，共 **18 字节**。**`flowinfo`／`scope_id` 不在 v1**
  （link-local 与 scope 另立条款，仍只接受**数字地址**、无 `getaddrinfo`／DNS）；`AF_UNIX` 仍按 `CP-21`；
  Winsock 的 `AF_INET6`＝23 只是 provider 适配层的映射，**不进入** guest／线格式（归 `R2`，本层只用 10）。
  **ABI 不升版**：族号与线格式是**数据约定**，不新增 vtable 槽位、不改任何函数签名与结构体布局
  ⇒ `PA_ABI_MINOR` 保持 **18**（`AB-41` 的升版判据是"追加槽位／改布局"，本条不在其内；alpha 未冻结，
  `AB-81` 亦不构成冻结承诺）。旧 provider 对 IPv6 仍表现为 `EAFNOSUPPORT`（＝今日行为，不构成对既有
  槽位的语义变更）。
- **CP-10** 接口面只允许**裸数据**与**不透明句柄**：**禁止**泛型／单态化（`REQUIREMENTS.md` 后果 4）；可异步化路径上**禁止**传递或触碰 VM 对象（`DESIGN.md` §3 不变量 4）。
- **CP-11** 每个能力调用点**必须** `catch_unwind`：Rust panic **禁止**穿过 provider 边界，宿主侧异常也**禁止**穿进 VM（`DESIGN.md` §3 不变量 3 的对偶）。
- **CP-12** 接口 crate（能力形状）**必须**只含类型与函数指针，**禁止**含任何真实机器实现；真实机器实现只允许在独立运行时 crate（`DESIGN.md` §7）。
- **CP-13** 每实例**必须**有独立的能力表与根能力；**禁止**进程级能力表、命名空间或单例（`DESIGN.md` §3 不变量 2，同 `OM-1`／`OM-4`）。
- **CP-14** 句柄**禁止**出现在 Python 可见的值里：Python 层只见 `fd`（`int`）及由其派生的整数（第 2 节）。
- **CP-15** 宿主对象／方法的暴露**必须**走本文件这同一套授权模型，**禁止**另立"注册即授予"的旁路（`OM-37`、`DESIGN.md` §8.3）。

---

## 6. 句柄生命周期

> 跨 ABI 的借用／转移语义、有效期，以及"注册"这个动作本身的形状归 `SPEC-c-abi.md`；本节只定能力对象的**语义**生命周期。

- **CP-16** 能力对象**必须**由 provider 创建；其生命周期**至少**覆盖"实例持有它的整段时间"。VM 仍持有时**禁止**回收，也**禁止**要求调用方在同一调用窗口内反复重新获取。
- **CP-17** 外部资源释放的**唯一**入口是能力槽位 `close`：它**必须**存在、**必须**幂等；由谁调用（`os.close`、`_io` 的终结器、实例销毁）归 VM 侧与 `SPEC-c-modules.md`，本文件只要求实例销毁**必须**兜底（CP-19）。
- **CP-18** 对已关闭句柄的再次操作**必须**返回机器错误（`EBADF` 形状），**禁止**是未定义行为。
- **CP-19** 实例销毁**必须**释放全部能力表条目，**不依赖**回收器先跑完（同 `OM-2`）；实例中断**必须**使该实例所有在途的可异步化调用进入取消流程（CP-26），并在中断返回前把能力表恢复到一致状态。
- **CP-20** 根能力**必须**在创建实例时显式给出；**禁止**"未给根能力时默认全权"的兜底——独立运行时的"真实机器"也只是显式注入的一个 provider（`DESIGN.md` §7）。

---

## 7. 路径与根能力

- **CP-21** 路径解析**必须**在 VM 侧完成：绝对路径相对**根能力**解析（chroot 语义），`..` 与符号链接**禁止**跳出根（`DESIGN.md` §7.4）。provider 侧的"路径"只是相对当前能力对象的一层名字。
- **CP-22** `cwd` **必须**是实例状态，且与根能力一起定义；受限 provider 下 `os.getcwd()` **必须**返回一个看起来合法的值（`DESIGN.md` §7.4）。
- **CP-23** provider 未提供 `/proc`／`/dev`／`/sys` 时，访问**必须**表现为 `FileNotFoundError`，**禁止**表现为"未实现"（`DESIGN.md` §2 的两种失败之分）。
- **CP-24** 环境与身份的残余权威（cwd、`getpid`、`getuid`、`time`）**禁止**绕过本层：受限 provider **只能**给受控值或常量（`DESIGN.md` §7.1）。

---

## 8. 可异步化与取消

- **CP-25** 每个槽位**必须**显式声明异步分类（可异步化／不可异步化）。**缺失即注册失败**，**禁止**默认值——默认值就是数据竞争（`DESIGN.md` §7.2）。分类判据本身见 §13-4。
- **CP-26** 可异步化槽位**必须**只收发裸数据与 OS 句柄；其签名**禁止**含 VM 对象类型（编译期可断言，见 `T-CP-9`）。
- **CP-27** 可异步化调用**必须**支持取消令牌：调用方**必须**能请求取消，并**必须**用**可取消的等待**（带超时／轮询）取回结果，**禁止**无限阻塞（`DESIGN.md` §7.2）。
- **CP-28** 取消结果**必须**是三者之一——未开始／已取消／已完成；返回"已取消"之后**禁止**再有该调用的后续副作用。
- **CP-29** 不可异步化槽位**必须**留在 VM 线程（同步窗口）；**禁止**为了"更可中断"把它们送进 worker（`DESIGN.md` §7.2）。
- **CP-30** 域 vtable **必须**带 `version: u32` ＋ `size: u32` 的**公共头**；**字段的具体形状与编码以已落地的 `pa_capabilities.h` 为唯一处定义**（§12.17 A1；`size` 字段由本条自身规定，不引其它条款）。槽位返回的是**三态结果**——成功／机器错误／未实现（`CP-5`），**不是** `pa_status`（跨边界函数的返回约定不一样，别混）。注册时校验版本与尺寸，不符即注册失败且**可诊断**（`AB-40`，禁止静默降级）。版本策略见 `AB-39`／`AB-40`／`AB-41`（**已决**）。

---

## 9. 每域契约

下面列的槽位是**语义**（名字与语义）；**参数怎么摆以 C 布局为准 —— 唯一处定义是已落地的 `pa_capabilities.h`（`§12.17 A1`；此前无权威定义）**；错误怎么带、句柄怎么借出归 `SPEC-c-abi.md`。逐模块还需要的新槽位，按 §1 的归属规则**先在本文件领号**。

每节末尾的异步分类是**建议值**；实现仍**必须**按 CP-25 显式声明，缺失即注册失败。

### 9.1 `fs` —— 文件系统（`posix`、`_io`）

语义：POSIX 文件／目录语义。权威是**目录能力**：`open` 的相对名字由 VM 解析器沿根能力逐段解析（CP-21）。

| 槽位 | 语义 |
|---|---|
| `open(name, flags, mode)` | 返回文件能力 |
| `stat(name)` / `fstat(file)` | 元信息（字段集见 §2） |
| `listdir(dir)` | 名字序列 |
| `mkdir(name, mode)` / `rmdir(name)` | 目录创建／删除 |
| `unlink(name)` / `rename(a, b)` | 删除／改名 |
| `readlink(name)` / `symlink(target, name)` | 符号链接（解析仍受 CP-21 约束） |
| `chmod(name, mode)` / `utime(name, atime, mtime)` | 元信息修改 |
| `read(file, n)` / `write(file, buf)` | 文件读写 |
| `seek(file, offset, whence)` / `tell(file)` | 位置 |
| `truncate(file, size)` / `fsync(file)` | 截断／落盘 |
| `close(handle)` | 释放（CP-17） |
| `stat_times(name)` | **时间戳**（`FileTimes { atime_ns, mtime_ns, ctime_ns }`，三个 **i64 纳秒**字段；取不到的字段为 `0`、provider **不编造**）——`stat_result` 的 `st_*time*` 字段来源；槽为 null ⇒ 该操作未实现（`CP-3`） |
| `pipe()` | **管道**：造一个管道，交**两个不透明句柄**（读端先、写端后）。`fd` 仍归 VM 的实例能力表（`CP-31`）——provider 不认识 `fd`；槽为 null ⇒ `os.pipe` 未实现（`CP-3`） |

**追加式改动**：`stat_times`（次版本 2）与 `pipe`（次版本 4）都是 `CpFsVtable` **表尾追加**的槽
（`AB-44`）⇒ 按 `AB-41` **次版本 +1**、旧宿主**仍可用**（`AB-43` 以 `min(宿主 size, 自身 size)` 为界读；
新槽读不到 ⇒ 未实现，`CP-3`）。版本号是**共用版本号**（`CP-30`／`AB-39`），当前值见 `SPEC-c-abi.md` §12。

**建议**：`dup`／`fdopen` 一类由实例能力表复制槽位实现（CP-14／CP-31），**不需要** provider 提供。
可异步化：上表全部。

### 9.2 `net` —— 网络（`_socket`、`select`）

| 槽位 | 语义 |
|---|---|
| `socket(family, type, proto)` | 返回 socket 能力 |
| `connect(sock, addr)` / `bind(sock, addr)` / `listen(sock, backlog)` / `accept(sock)` | 连接生命周期，`accept` 返回（socket 能力，地址） |
| `send(sock, buf)` / `recv(sock, n)` / `shutdown(sock, how)` | 收发 |
| `getsockname(sock)` / `getpeername(sock)` | 地址 |
| `getsockopt(sock, level, name)` / `setsockopt(sock, level, name, value)` | 选项 |
| `poll(fds, timeout_ns)` | 就绪集合——`select.select`／`select.poll` 的底座 |
| `socketpair(family, type, proto)` | 返回**一对** socket 能力（local-only，**无地址**）；语义见 `CP-38` |
| `close(handle)` | 释放（CP-17） |

地址**必须**是"地址族编号 ＋ 裸字节"（IPv6 见 `CP-47`），**禁止**在接口里出现 Python 对象。
可异步化：`poll` 之外全部；`poll` 是"等待"，其取消走 CP-27。

### 9.3 `proc` —— 进程（`posix`(fork/exec)、`_signal`）

| 槽位 | 语义 |
|---|---|
| `spawn(argv, env, fds)` | 创建进程，返回进程能力（fork＋exec 的合成；具体分解由 `SPEC-c-modules.md` 定） |
| `waitpid(proc, options)` | 等待并回收 |
| `kill(proc, sig)` | 发信号 |
| `pipe()` | 返回一对文件能力 |
| `close(handle)` | 释放（CP-17） |

信号**接收**（`_signal` 的处理分发）触碰 VM 状态，属不可异步化，具体形状待 `SPEC-c-modules.md` 提号。
可异步化：`spawn`／`waitpid`／`kill`／`pipe`。

### 9.4 `clock` —— 时钟（`time`）

| 槽位 | 语义 |
|---|---|
| `time_ns()` / `monotonic_ns()` | 墙钟／单调钟 |
| `sleep_ns(n)` | 可取消的睡眠（CP-27） |
| `resolution_ns()` | 时钟精度 |
| `localtime(secs)` | 本地时间 ⇒ `CpTm`（形状见下） |
| `strftime(fmt, tm)` | 按 `CpTm` 格式化 ⇒ 字符串 |
| `mktime(tm)` | `CpTm` ⇒ 秒 |

**追加式改动**：`localtime`／`strftime`／`mktime` 是 `CpClockVtable` **表尾追加**的三个槽（`AB-44`）⇒
按 `AB-41` **次版本 +1**、旧宿主**仍可用**（`AB-43` 以 `min(宿主 size, 自身 size)` 为界读；读不到新槽
⇒ 未实现，`CP-3`）。版本号是**共用版本号**（`CP-30`／`AB-39`），当前值见 `SPEC-c-abi.md` §12。

**`CpTm`**：跨 ABI 的**裸结构**，C 布局＝参照 `struct tm` 的九项（`tm_sec`／`tm_min`／`tm_hour`／
`tm_mday`／`tm_mon`／`tm_year`／`tm_wday`／`tm_yday`／`tm_isdst`，**各 i32**）＋ `tm_gmtoff: i64`
＋ `tm_zone[16]` ＋ `tm_zone_len: u32`；**字段顺序即线格式**，不含 VM 对象（`CP-10`）。

时区规则**不**在本域：`zoneinfo` 是纯 Python，数据经 `fs` 读（`DESIGN.md` §9）。
可异步化：全部。

### 9.5 `random` —— 随机（`_random`、`os.urandom`）

| 槽位 | 语义 |
|---|---|
| `getrandom(buf)` | 填满熵源 |

**伪随机算法不在能力层**：`_random` 的实现与种子策略归 C 层模块（`SPEC-c-modules.md`），本域只给熵。
可异步化：是。

### 9.6 `env` —— 环境与身份（`posix`）

| 槽位 | 语义 |
|---|---|
| `getenv(name)` / `environ()` | 环境变量 |
| `getpid()` / `getuid()` / `geteuid()` / `getgid()` / `getegid()` | 身份 |
| `uname()` | 系统标识 |

受限 provider **只能**给受控值／常量（CP-24）。
可异步化：全部。

### 9.7 `tty` —— 终端（`termios`、`readline`、`_curses`）

| 槽位 | 语义 |
|---|---|
| `isatty(fd)` | 是否终端 |
| `getattr(fd)` / `setattr(fd, attrs)` | 终端属性 |
| `winsize(fd)` | 窗口大小 |
| `readline(prompt)` | 行读取（`readline` 的底座） |

可异步化：全部。

### 9.8 `locale` —— 区域与编码（`_locale`、`_codecs*`、`unicodedata`）

| 槽位 | 语义 |
|---|---|
| `setlocale(category, value)` / `localeconv()` | 区域设置与约定 |
| `table(name, offset, n)` | 编码／Unicode 数据表的读取入口 |

表**来源**（随附数据？生成？）**未决**，见 §13-7；本文件只要求存在一个受控读取入口，**禁止**在别处私自定表格式。
可异步化：全部。

### 9.9 `ipc` —— 进程内共享（`_thread`、`mmap`、`_posixshmem`）

| 槽位 | 语义 | 可异步化 |
|---|---|---|
| `mmap(...)` / `shm_open(name, flags, mode)` / `shm_unlink(name)` | 共享内存与映射 | 是 |
| `thread_*` | `_thread` 的线程创建与同步原语 | **否**——触碰 VM 对象，线程语义归 VM 侧（`DESIGN.md` §5） |

---

### 9.10 `event` —— 宿主事件源（宿主事件循环；`ADR-005` S1 计划域）

> **状态**：S3 已落地（2026-11-21，`PA_ABI_MINOR` 16）；`PA_DOMAIN_EVENT`=9；未注册时行为同旧宿主。

| 槽位 | 语义 | 可异步化 |
|---|---|---|
| `wait(entries, timeout_ns)` | 等待就绪/完成事件；条目含 opaque `key` ＋ `events`；两段式出参 | 是（宿主侧阻塞/回调由 provider 决定） |
| `notify(key, events)` | **可选**：宿主侧唤醒某 key | 是 |
| `cancel(key)` | **可选**：取消某 key 上的等待；`timeout` 与 `cancel` **必须**可区分 | 是 |

- **CP-40** **`event` 是可选域**：未注册时不得影响既有九域；注册失败**禁止**让实例创建失败
  （`CP-2`）。`CpEventVtable` 的公共头沿用 `CP-30`（`version`／`size`／`state`）。
- **CP-41** **`CpEventVtable` 形状**（表尾追加；字段顺序即线格式）：
  `version:u32`、`size:u32`、`state:*mut c_void`、
  `wait: Option<fn(*mut c_void, *const CpEventEntry, usize, i64, *mut CpEventEntry, usize, *mut usize, *mut i32) -> CapStatus>`、
  `notify: Option<fn(*mut c_void, u64, i32, *mut i32) -> CapStatus>`、
  `cancel: Option<fn(*mut c_void, u64, *mut i32) -> CapStatus>`；
  `CpEventEntry { key:u64, events:i32, revents:i32 }`（`repr(C)`，与 `pollfd` 同形）。
- **CP-42** **`wait` 语义**：`timeout_ns < 0` ⇒ 无限等待；`= 0` ⇒ 非阻塞探测；`> 0` ⇒ 有界等待。
  出参两段式：`out_len` 回**总就绪数**，provider 只写 `min(总长, 容量)`；容量不足由调用方扩容重试。
  无就绪且超时 ⇒ `PA_OK` 且 `out_len = 0`；**禁止**伪造事件。
- **CP-43** **事件位**：`events`／`revents` 采用 POSIX `poll(2)` 规范值（`CP-10` 的 `POLLIN` 一族）；
  provider 不认识的位**必须**忽略而不是报错；`revents` 只反映本次就绪的位。
- **CP-44** **取消与超时的区分**：`pa_interrupt` 必须在**有限时间内**让 `wait` 返回；
  取消走 `PA_ERR_INTERRUPT` 口径（`CP-27`／`CP-28`），**不得**伪装成超时（`out_len = 0` 且 `PA_OK`）；
  provider 不可取消时**必须**如实返回未实现（`CP-3`），不得声称可取消。
- **CP-45** **`notify`／`cancel` 是可选槽**：`None` ⇒ 该操作未实现（`CP-3`）；宿主**禁止**假设它们存在。
  即使没有 `notify`，provider 也可通过自己的事件源唤醒 `wait`。
- **CP-46** **事件源适配器边界**：JS（JSPI/Asyncify/回调）、native（epoll/kqueue/WSAPoll/IOCP）、
  RTOS 都是 `event` 的 provider adapter；**内核不得**出现 OS 原语。`event` 不替代 `fs`／`net`，
  只提供“何时可继续”的契约；asyncio 的 facade 映射属 `ADR-002`，不在本域内定义。

---

## 10. VM 侧 POSIX 适配层

- **CP-31** **实例能力表**：`fd` 的分配／释放／复制（含 `dup2`）**必须**在本层完成，`fd` 就是表下标（CP-14）。
- **CP-32** **路径解析器**：CP-21／CP-22 的实现位置；provider 侧**禁止**再度解释绝对路径。
- **CP-33** **机器错误 → Python 异常**的映射：provider 只给机器错误形状，映射表归 `SPEC-c-modules.md`；**临时假设**：按 `errno` 一一对应，本文件不钉具体类。
- **CP-34** **未实现 → Python 层**的呈现归 `SPEC-c-modules.md`（**临时假设**：一个独立异常，不复用 `OSError` 家族；CM- 未写出前不得据此实现）。
- **CP-35** 跨线程边界**必须**由本层把 VM 对象转成裸数据后再交给 worker；worker 返回后**必须**由本层把裸数据还原成 VM 侧值。**禁止**让 VM 对象进入 worker（CP-26）。
- **CP-36** 预算与记账在本层之内完成，**禁止**对外暴露（CP-8）。

---

## 11. 验收（可测性质）

| 编号 | 测试 |
|---|---|
| T-CP-1 | 域／槽位未实现时：创建实例成功，调用返回"未实现"（CP-2／CP-3／CP-5） |
| T-CP-2 | 宿主已实现但拒绝：返回真实机器错误（`PermissionError` 一类），与 T-CP-1 可区分（CP-6） |
| T-CP-3 | `fd` 是 `int`：`select.select([fd])`、`os.dup2`、`socket.fileno()` 照常工作（CP-14／CP-31） |
| T-CP-4 | 受限 provider 下 `..` 与符号链接无法跳出根能力（CP-21） |
| T-CP-5 | 受限 provider 下 `/proc`、`/dev`、`/sys` 报 `FileNotFoundError`（CP-23） |
| T-CP-6 | CI 静态检查：VM 核心与接口 crate 无平台依赖（`CX-4`；`CP-4`、`CP-12`） |
| T-CP-7 | 两个实例的能力表互不可见；销毁任一实例后无残留句柄（CP-13／CP-19） |
| T-CP-8 | 未声明异步分类的域／槽位注册失败，不落默认值（CP-25） |
| T-CP-9 | 编译期断言：可异步化槽位的签名不含 VM 对象类型（CP-26） |
| T-CP-10 | 可异步化调用挂起时中断实例：调用以"已取消"返回，无后续副作用，脚本不悬挂（CP-19／CP-27／CP-28） |
| T-CP-11 | 同一脚本在真实机器 provider 与受限 provider 下**写法不变**（`DESIGN.md` §12 M5；判据见 `PLAN-milestones.md` §6 的 M5） |
| T-CP-12 | 关闭后再操作返回机器错误，且 `close` 幂等（CP-17／CP-18） |
| T-CP-13 | 能力接口 crate 内不存在真实机器实现（`CX-5`；`CP-12`） |
| T-CP-14 | `event` 未注册 ⇒ 实例可创建、调用"未实现"；注册后 `wait` 的就绪/超时两段式语义符合 CP-42（S3 实现后） |
| T-CP-15 | `event.wait` 的取消与超时**可区分**：`pa_interrupt` ⇒ 取消口径，超时 ⇒ 空集合 `PA_OK`（CP-44） |
| T-CP-16 | `notify`／`cancel` 为 `None` 时调用返回"未实现"，不假装成功（CP-45） |
| T-CP-17 | IPv6 `sockaddr` v1.1 线格式：18 字节往返不丢信息、端口大端、长度不符**拒绝**；族号 canonical＝10（`out_family` 口径同此）；旧 provider 对 IPv6 回 `EAFNOSUPPORT`（CP-47） |

---

## 12. 未决（引用 `DESIGN.md` §13）

- **`§13-10` 的剩余开放**（`MS-9` 规范化容差、`MS-13` 基线语料范围下限）→ 决定 `T-CP-11`
  何时真正可跑。

> 原先列的 `§13-2`／`§13-4`／`§13-16`／`§13-1`／`§13-7` **均已决**，见 `DESIGN.md` §13 的"已决"。

> 别处（`SPEC-c-abi.md`／`SPEC-c-modules.md`）写到一半发现需要新槽位时，按 §1 的归属规则回到本文件领号，
> **禁止**在别处定义能力函数——这是 `SPEC-INDEX.md` §4 划给本文件的唯一归属。

---

## 13. 尚未写出（本规格自己缺的节）

`SPEC-INDEX.md` §5 第 6 条要求 `v0` 规格显式列出缺口。

**无未写小节。** 已声明的推迟项：

| 推迟的细节 | 去处 |
|---|---|
| `errno` → Python 异常的**映射表** | `SPEC-c-modules.md`（`CM-`）；本文件只定"映射在本层完成"（`CP-33`） |
| "未实现"在 Python 层的**异常形态** | `SPEC-c-modules.md`（`CP-34`，含临时假设） |
