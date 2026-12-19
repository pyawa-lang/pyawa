// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **A-4 P0（round 297）**：挂起内核的**每帧续点**（一条 opcode 最多一个）。
///
/// 语义：某条 opcode 需要调用用户 Python 代码时，不嵌套 `execute`，而是：
///   1. handler 先 `begin_suspension(opcode, ip, operand_slots)` 登记续点，并在真正可能回调
///      用户代码的区间 `arm_suspension(true)`；
///   2. `call_callable` 走到"要跑脚本函数体"那一步时，发现当前帧 armed：
///      - 若 `memo` 里还有上次已完成的调用结果 ⇒ **消费一个**（返回它，不再执行）；
///      - 否则把准备好的帧以 [`crate::executor::ExecError::SuspendScriptCall`] 交回驱动，
///        父帧保持挂起（操作数**留在值栈上**，handler 用 peek 而不是 pop）；
///   3. 驱动压入子帧；子帧返回 ⇒ 结果追加进 `memo`、**把 decoder 回卷到 `ip`** 重放该指令；
///      子帧抛异常 ⇒ 驱动先按 `operand_slots` 弹掉操作数、清续点，再按正常异常表派发；
///   4. handler 重放时重新 arm，逐个消费 `memo`（调用序列在给定结果下是确定的 ⇒ 透明重放），
///      结束时 `finish_suspension` 清掉续点并释放 `memo` 引用。
///
/// **为什么放 Frame**：GC 根沿 `current_frame`／`f_back` 链走（`instance/gc.rs`），`memo` 里的
/// 引用必须进 `frame_traverse`；不要放 operand 对象（别名/布局/ABI 问题）或值栈幽灵槽。
pub struct Suspension {
    /// 挂起的 opcode 编号（重放时校验，防串到别的指令）。
    pub opcode: u8,
    /// 该指令的码元偏移（子帧返回后把 decoder 回卷到这里重放）。
    pub instruction_pointer: usize,
    /// 指令从值栈取走的格数（异常回退时驱动负责弹掉，模拟"旧路径先 pop 再调"的栈形状）。
    pub operand_slots: u8,
    /// 是否允许 `call_callable` 把**脚本调用**交回驱动（只在可能回调用户代码的区间置位）。
    pub armed: bool,
    /// 已完成的子调用返回值（**本状态持有引用**；重放时按调用序号消费）。
    pub memo: Vec<NonNull<Header>>,
    /// 重放时已消费的 `memo` 个数（＝下一次要发的用户调用序号）。
    pub cursor: usize,
    /// **A-4 P3**：子调用抛 `StopIteration` 时**不要**派发进父帧异常表，而是存进
    /// `pending_exception`、回卷重放（`for`／`next` 的"耗尽"是正常控制流）。
    pub capture_stop_iteration: bool,
    /// **A-4 P3**：被捕获的 `StopIteration`（**本状态持有一份引用**；重放时 handler 取走）。
    pub pending_exception: Option<NonNull<Header>>,
    /// **A-4 P4b-2**：挂起的 A-1 `repr` worklist（元素用户 `__repr__` 的子帧返回后续跑）。
    /// 快照持有容器/pending 引用与 `repr_guard` 地址 ⇒ 进 `frame_traverse`、清帧归还。
    pub(crate) native_plan: Option<NativePlan>,
    /// **A-4 P3b2b-1b**：`FOR_ITER` 的 FilterLike 嵌套谓词链（`ChainPlan`）。
    pub(crate) chain_plan: Option<crate::builtin_objects::chain_plan::ChainPlan>,
}

