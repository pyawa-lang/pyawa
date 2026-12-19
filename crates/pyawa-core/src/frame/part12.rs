// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
/// 帧操作的失败形态。**BC-43**：越界**必须**报错，**禁止** UB 或静默扩容。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// 值栈已达 `co_stacksize`。失败时调用方**仍持有**那个引用。
    StackOverflow { capacity: usize },
    /// 值栈为空时弹出。
    StackUnderflow,
    /// 局部槽／cell 槽下标越界。
    /// **`site`**：哪个访问器报的 ✓（第 266 轮加：四处曾"都不触发"⇒ 先让错误**自己说清**在哪儿 ✓）。
    SlotOutOfRange {
        slot: usize,
        count: usize,
        site: &'static str,
    },
    /// 已经挂起／尚未挂起时做了相反的操作。
    WrongSuspendState { suspended: bool },
}

