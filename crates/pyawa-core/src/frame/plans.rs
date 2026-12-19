// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Frame {
    /// **A-4 P4b-2**：挂起 A-1 `repr` worklist（必要时新建续点；快照所有权转移给本条）。
    pub(crate) fn set_native_plan(&self, plan: NativePlan) {
        let mut slot = self.suspension.borrow_mut();
        if slot.is_none() {
            *slot = Some(Box::new(Suspension {
                opcode: 0,
                instruction_pointer: self.instruction_pointer.get(),
                operand_slots: 0,
                armed: false,
                memo: Vec::new(),
                cursor: 0,
                capture_stop_iteration: false,
                pending_exception: None,
                native_plan: None,
                chain_plan: None,
            }));
        }
        slot.as_mut().expect("刚建好").native_plan = Some(plan);
    }

    /// **A-4 P4b-2**：取走 repr worklist 快照（所有权交给调用方）。
    pub(crate) fn take_native_plan(&self) -> Option<NativePlan> {
        self.suspension
            .borrow_mut()
            .as_mut()
            .and_then(|state| state.native_plan.take())
    }

    /// **A-4 P4b-2**：放弃 repr worklist（归还引用/摘 guard；保留续点本身）。
    pub(crate) fn clear_native_plan(&self, instance: &Instance) {
        if let Some(plan) = self.take_native_plan() {
            plan.release(instance);
        }
    }

    /// **A-4 P4b-2**：本帧是否允许 A-1 worklist 在元素脚本 dunder 处挂起。
    pub(crate) fn set_chain_plan(&self, plan: crate::builtin_objects::chain_plan::ChainPlan) {
        let mut slot = self.suspension.borrow_mut();
        if slot.is_none() {
            *slot = Some(Box::new(Suspension {
                opcode: 0,
                instruction_pointer: self.instruction_pointer.get(),
                operand_slots: 0,
                armed: false,
                memo: Vec::new(),
                cursor: 0,
                capture_stop_iteration: false,
                pending_exception: None,
                native_plan: None,
                chain_plan: None,
            }));
        }
        slot.as_mut().expect("刚建好").chain_plan = Some(plan);
    }

    pub(crate) fn take_chain_plan(
        &self,
    ) -> Option<crate::builtin_objects::chain_plan::ChainPlan> {
        self.suspension
            .borrow_mut()
            .as_mut()
            .and_then(|state| state.chain_plan.take())
    }

    pub(crate) fn clear_chain_plan(&self, instance: &Instance) {
        if let Some(plan) = self.take_chain_plan() {
            plan.release(instance);
        }
    }

    pub(crate) fn native_plan_armed(&self) -> bool {
        self.native_plan_armed.get()
    }

    pub(crate) fn set_native_plan_armed(&self, armed: bool) {
        self.native_plan_armed.set(armed);
    }

    /// **A-4 P3**：清掉未消费的完成模式并归还它持有的引用（`next` 默认值等）。
    pub(crate) fn clear_call_completion(&self, instance: &Instance) {
        if let Some(mode) = self.call_completion.borrow_mut().take() {
            match mode {
                CallCompletion::Override(value) | CallCompletion::NextDefault(value) => {
                    // SAFETY: 这份由完成模式持有。
                    unsafe { instance.release_object(value.as_ptr()) };
                }
                CallCompletion::Result | CallCompletion::Text(_) | CallCompletion::NativeChild => {}
            }
        }
    }

    /// **重放开始**：调用序列从 #0 重跑 ⇒ `cursor` 归零（`memo` 是"每次重放都会重新消费一遍"
    /// 的结果日志，不是一次性队列）。
    pub(crate) fn rewind_suspension_cursor(&self) {
        if let Some(state) = self.suspension.borrow_mut().as_mut() {
            state.cursor = 0;
        }
    }

    /// 子帧返回：把返回值（**新引用**）追加进 `memo`；没有续点时归还并返回 false。
    pub(crate) fn push_suspension_result(&self, instance: &Instance, value: NonNull<Header>) -> bool {
        let mut slot = self.suspension.borrow_mut();
        let Some(state) = slot.as_mut() else {
            // SAFETY: 调用方交来的是新引用，本函数没有接手。
            unsafe { instance.release_object(value.as_ptr()) };
            return false;
        };
        state.memo.push(value);
        true
    }

    /// 正常完成：清续点并释放 `memo` 持有的全部引用。
    pub(crate) fn finish_suspension(&self, instance: &Instance) {
        let Some(state) = self.suspension.borrow_mut().take() else {
            return;
        };
        for value in state.memo {
            // SAFETY: 每项都是续点新增的一份引用。
            unsafe { instance.release_object(value.as_ptr()) };
        }
        if let Some(exception) = state.pending_exception {
            // SAFETY: 这份由续点持有。
            unsafe { instance.release_object(exception.as_ptr()) };
        }
        if let Some(plan) = state.native_plan {
            plan.release(instance);
        }
        if let Some(plan) = state.chain_plan {
            plan.release(instance);
        }
    }

    /// **异常回退**：清续点、释放 `memo`，返回调用方需要从值栈弹掉的格数
    /// （模拟旧路径"先 pop 操作数再调用"的栈形状，供异常表按原 depth 派发）。
    pub(crate) fn cancel_suspension_for_raise(&self, instance: &Instance) -> u8 {
        let Some(state) = self.suspension.borrow_mut().take() else {
            return 0;
        };
        let operands = state.operand_slots;
        for value in state.memo {
            // SAFETY: 每项都是续点新增的一份引用。
            unsafe { instance.release_object(value.as_ptr()) };
        }
        operands
    }

    /// **S2（按帧）**：本帧下一次字节码 CALL 的延迟目标（借用）。
    pub(crate) fn deferred_target(&self) -> Option<NonNull<Header>> {
        self.deferred_target.get()
    }

    /// 设置延迟目标（`call_from_bytecode` 用；只持有借用指针，不增删引用）。
    pub(crate) fn set_deferred_target(&self, target: Option<NonNull<Header>>) {
        self.deferred_target.set(target);
    }

    /// **A-4 P2**：置位"下一次内层脚本调用"的 CALL 完成模式（**接手** `Override` 的那份引用）。
    pub(crate) fn set_call_completion(&self, mode: CallCompletion) {
        *self.call_completion.borrow_mut() = Some(mode);
    }

    /// **A-4 P2**：取走完成模式（一次性）；`Override` 的引用所有权交给调用方。
    pub(crate) fn take_call_completion(&self) -> Option<CallCompletion> {
        self.call_completion.borrow_mut().take()
    }

    /// **BC-47**：挂起——把值栈**整体搬进**恢复点，并记下指令指针与异常表游标。
    /// 值栈项的所有权不变（只是换了存放位置），因此不会重复计数。
    pub fn suspend(&self) -> Result<(), FrameError> {
        if self.suspended.get() {
            return Err(FrameError::WrongSuspendState { suspended: true });
        }
        let stack = core::mem::take(&mut *self.stack_mut());
        *self.resume.borrow_mut() = Some(ResumePoint {
            instruction_pointer: self.instruction_pointer.get(),
            exception_cursor: self.exception_cursor.get(),
            stack,
        });
        self.suspended.set(true);
        Ok(())
    }

    /// **BC-47**：从恢复点继续——指令指针、值栈镜像、异常表游标一并还原。
    /// 放一个"恢复时要先抛"的异常（**新引用**，由帧接手；返回被顶下来的旧值）。
    /// 本地追踪是否启用（借用）。
    pub fn trace_active(&self) -> bool {
        self.trace_active.get()
    }

    /// 设置本地追踪开关。
    pub fn set_trace_active(&self, active: bool) {
        self.trace_active.set(active);
        if !active {
            self.trace_last_line.set(-1);
        }
    }

    /// 上次下发 `'line'` 事件的行号。
    pub fn trace_last_line(&self) -> i64 {
        self.trace_last_line.get()
    }

    /// 记下已下发的行号。
    pub fn set_trace_last_line(&self, line: i64) {
        self.trace_last_line.set(line);
    }

    pub fn set_pending_raise(
        &self,
        exception: Option<NonNull<Header>>,
    ) -> Option<NonNull<Header>> {
        self.pending_raise.replace(exception)
    }

    /// 取走"恢复时要先抛"的异常（**交出引用**，调用方按 `OM-20` 处理）。
    pub fn take_pending_raise(&self) -> Option<NonNull<Header>> {
        self.pending_raise.borrow_mut().take()
    }

    pub fn resume(&self) -> Result<(), FrameError> {
        if !self.suspended.get() {
            return Err(FrameError::WrongSuspendState { suspended: false });
        }
        if let Some(point) = self.resume.borrow_mut().take() {
            self.instruction_pointer.set(point.instruction_pointer);
            self.exception_cursor.set(point.exception_cursor);
            *self.stack_mut() = point.stack;
        }
        self.suspended.set(false);
        // **A-2b**：「挂起于 `yield from`」只在**挂起态**有意义；恢复执行后立刻清掉，
        // 避免执行中的帧被链路由误判（`_PyGen_yf` 在参照里也只在挂起态返回子迭代器）。
        self.suspended_yield_from.set(false);
        Ok(())
    }

    /// **A-2b**：挂起时恢复点值栈的栈顶（**借用**；`_PyGen_yf` 等价判据用）。
    ///
    /// 挂起时值栈被**搬进**恢复点（`stack` 本体为空）⇒ 不能直接 `peek()`。
    pub fn suspended_stack_top(&self, instance: &Instance) -> Option<NonNull<Header>> {
        self.resume
            .borrow()
            .as_ref()
            .and_then(|point| point.stack.last().copied())
            .and_then(|slot| slot.identity_ptr(instance))
    }

    /// 供测试与调试：挂起时恢复点的（指令指针，异常表游标，栈深）；未挂起为 `None`。
    pub fn resume_point(&self) -> Option<(usize, usize, usize)> {
        self.resume
            .borrow()
            .as_ref()
            .map(|point| (point.instruction_pointer, point.exception_cursor, point.stack.len()))
    }
}

