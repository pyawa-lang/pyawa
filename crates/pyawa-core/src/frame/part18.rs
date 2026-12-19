// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **A-4 P2（round 299）**：字节码 `CALL` 的**一次性完成模式**（按帧）。
///
/// 用途：`CALL` 命中的是"用户类实例化"或"用户可调用对象"时，真正的用户脚本调用是**内层**
/// （`__init__`／`__call__`），不是 `call_from_bytecode` 的最外层目标。内层脚本帧交给驱动后，
/// 驱动需要知道"子帧返回后怎么完成这条 CALL"：
///
/// - [`CallCompletion::Result`]：子帧返回值**就是** CALL 的结果（实例的 `__call__`）；
/// - [`CallCompletion::Override`]：子帧返回值忽略，CALL 的结果是这个**预先建好的对象**
///   （类实例化：`__new__`／槽已给出实例，`__init__` 只负责初始化；驱动还要校验它返回 `None`）。
///
/// **所有权**：`Override` 里的引用由本模式持有；消费方（`call_callable` 的挂起点 →
/// `ExecError::DeferredScriptCall::result_override` → 驱动 `FrameSlot`）负责归还，未消费的由
/// 守卫／清帧路径归还。**GC**：它可能在子帧执行期间只被 Rust 侧持有 ⇒ 进 `frame_traverse`。
pub enum CallCompletion {
    Result,
    Override(NonNull<Header>),
    /// **A-4 P3**：`next(obj)`／`next(obj, default)` 的用户 `__next__`：正常返回值即结果；
    /// 子帧抛 `StopIteration` 且带 `default` 时由驱动吞掉异常并压 `default`。
    NextDefault(NonNull<Header>),
    /// **A-4 P4**：`repr(obj)`／`str(obj)` 的用户文本 dunder：子帧返回值必须是 `str`
    /// （否则驱动报 `TypeError: <label> returned non-string (type …)`），并作为 CALL 结果。
    Text(TextProtocol),
    /// **A-4 P4b-2**：A-1 `repr` worklist 里"元素用户 `__repr__`"的子帧；返回后由驱动
    /// 用续点里的 worklist 快照继续渲染整个容器（不是 CALL 的最终结果）。
    NativeChild,
}

