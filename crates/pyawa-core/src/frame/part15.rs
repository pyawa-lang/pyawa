// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **A-4 P5a-1b**：`NativePlan::resume` 的统一结果（driver 只按这四支处理）。
pub(crate) enum NativeStep {
    /// 完成：压回父帧值栈（新引用）。
    Done(NonNull<Header>),
    /// 需要再跑一个 native 续跑子帧（由 driver 建 `FrameSlot` 压栈）。
    Child {
        frame: NonNull<Header>,
        override_result: Option<NonNull<Header>>,
        next_default: Option<NonNull<Header>>,
        text_label: Option<TextProtocol>,
    },
    /// 异常已被父帧异常表接住，driver 继续。
    Handled,
    /// 未被接住／机器错误：driver 按 `Raised` 走 pending_raise，其余上抛。
    Error(crate::ExecError),
}

