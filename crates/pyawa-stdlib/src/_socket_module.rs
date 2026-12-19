// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `_socket` 模块（**P3-29 socket 战役第一轮** ✓）：`Lib/socket.py` 的 import 面。
//!
//! 上游 `socket.py` 在**导入期**要的恰好是：`import _socket` ＋ `from _socket import *`
//! （⇒ 本模块的 `__all__` 面）＋ `class socket(_socket.socket)`（可被子类化的类对象）
//! ＋ `hasattr(_socket.socket, "sendmsg"/"recvmsg")` 两个分支探测 ＋ `hasattr(_socket, "socketpair")`。
//! 本模块把这面补齐，**且把后续 `Lib/` 会查到的一整片常量一次到位**（census 42 个模块压着这一族 ✓）。
//!
//! ## 真面（本轮落地 ✓）
//!
//! - **456 个整型常量** ＋ `BDADDR_ANY`／`BDADDR_LOCAL` 两个字符串 ＋ **`has_ipv6`**
//!   —— 值**逐个照参照实测抄录**（本机 `python3` 3.14.4／Linux：`P3-29` 的"逐条对参照"口径 ✓）。
//!   这张表是**唯一真相点** ✓：将来按 `errno` 那套"宿主注入"口径收口时只需改这里。
//! - `socket` 类（参照里 `SocketType is socket` ✓）、`error`／`timeout`／`gaierror`／`herror`
//!   异常面：**存在性照参照**（`error is OSError`、`timeout is TimeoutError`、
//!   `gaierror`／`herror` 是 `OSError` 子类 ✓）。
//! - **28 个模块函数的名字与参数形态**：错参数报与参照同型的 `TypeError`
//!   （`_socket.htons()` ⇒ `takes exactly one argument (0 given)` 一类 ✓）。
//!
//! ## 本轮接线面（`P3-29` 首片 ✓：`socketpair` 真 I/O）
//!
//! - **`_socket.socketpair(family=AF_UNIX, type=SOCK_STREAM, proto=0)`**：经 `net` 能力域的
//!   `socketpair` 槽（`CP-38`）真发 `socketpair(2)`，返回**两个** `_socket.socket` 实例
//!   （参照实测：返回的是 socket 对象而非裸 int ✓；`Lib/socket.py` 的 `socketpair()` 依赖
//!   它们的 `detach()` ✓）。
//! - **`_socket.socket` 的构造／`fileno`／`detach`／`send`／`recv`／`close`**：真接线
//!   （状态放**实例属性** `_fd`／`_family`／`_type`／`_proto`，同 `_io`／`array` 先例 ✓）。
//!   `fd` 是 `net` provider 的不透明句柄原样（`CP-31` 的统一实例能力表**未**落地，见
//!   `crates/pyawa-core/src/instance/net.rs` 的模块文档）。
//! - 机器错误 → `OSError` 子类（按 `errno_map` 的**名字**映射 ✓，`CM-19`／`CM-20`）。
//!
//! ## 如实报错面（硬边界 ✓：**禁止假装连接成功**）
//!
//! 网络／描述符 I/O 属**能力域**（`CM-8`：外部世界必须经能力层）。本片**只**接 `socketpair`
//! 一族；其余仍**不做**真 syscall，也不返回假 fd：
//!
//! - **其余模块函数**（`getaddrinfo`／`gethostname`／`create_connection` 一族…）与
//!   `_socket.socket` 的其余方法（`bind`／`connect`／`sendto`…）：参数对了也**调用即**
//!   `NotImplementedError`（纯数据的那几个 —— `htons` 一族／`inet_*`／`CMSG_*` —— 同样如实报
//!   "未接线"，**不返回假值**）；
//! - `flags != 0` 的 `send`／`recv`：如实报未接线（首片只做 flags=0）。
//!
//! ## IPv6（`CP-47`；`R3`）
//!
//! guest 的 `AF_INET6` 常量是 **canonical 10**（Windows 参照 CPython 的 `socket.AF_INET6` 是 **23**，
//! 可观测差异见 `tests/conformance/divergences.md` 的 `DIV-14`）。地址线：
//! `bind`／`connect`／`connect_ex` 收 **4 元组** `(host, port[, flowinfo[, scopeid]])`
//! （2 元组按参照当 flowinfo/scope＝0），`host` 用能力层的 `parse_ipv6_literal`（**纯数据**、
//! 不做 DNS）；`flowinfo`／`scope_id` 非 0 如实 `OSError` 拒绝（`CP-47` v1 不带它们，link-local
//! 另立条款）。出参（`accept`／`getsockname`／`getpeername`）按 provider 回的 **canonical**
//! `out_family` 给 2 元组／4 元组，v6 文本走 `format_ipv6`（与 `inet_ntop` 同口径）。
//! `getaddrinfo` 接**数字** IPv6 字面量（DNS 仍不在 v1）。
//!
//! **平台边界**：`inet_pton`／`inet_ntop` 的真实实现只在 Windows CLI（`pyawa-runtime` 的
//! `install_cli_msvcrt_compat`，`R2`）；非 Windows 仍是如实桩（`NotImplementedError`）
//! ⇒ **IPv6 的端到端承诺只在 Windows CLI**（`RELEASE.md` 已写）。
//!
//! ## 未落地（如实记）
//!
//! - `CAPI`：参照是 `PyCapsule`，VM 没有这个载荷 ⇒ **不登记**（不是"给个假的" ✗）。
//! - `socket` 实例属性 `family`／`type`／`proto`／`timeout`：只登记**方法名**；
//!   属性存取会 `AttributeError`（`Lib/socket.py` 只在运行期 `__repr__` 里用它们 ✓）。
//! - `connect`／`bind`／`listen`／`accept`／`sendto`／`recvfrom`／`getsockopt`／`poll` 一族
//!   ＝ `P3-29` 后续片（要地址线 `CP-39` 与 `poll` 槽）。
//!
//! 本模块**不碰平台**（`CX-4`：`pyawa-stdlib/src` 在静态扫描范围内 ⇒ `#![forbid(unsafe_code)]`）。

use core::ptr::NonNull;
use pyawa_core::{build_class_from_parts, Header, Instance, NativeFn};

mod module;
pub(crate) use module::*;
pub use module::{NAME, DOC, build};
mod attributes;
pub(crate) use attributes::*;
mod operations;
pub(crate) use operations::*;

