// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **BC-47**：可挂起帧的恢复点——指令指针 ＋ 值栈镜像 ＋ 异常表游标。
///
/// 值栈是**搬进来**的（不是复制）：每一项的引用归属不变，因此不会重复计数。
/// 公开是为了让 `Frame` 的字段可见性与 `py_object!` 生成物一致（字段都是 `pub`）。
pub struct ResumePoint {
    /// 恢复时回到的码元偏移（`BC-33`）。
    pub instruction_pointer: usize,
    /// 恢复时的异常表游标（字节偏移，`BC-54`）。
    pub exception_cursor: usize,
    /// 值栈镜像（指针槽持有引用；标签槽无引用）。
    pub stack: Vec<TaggedValue>,
}


