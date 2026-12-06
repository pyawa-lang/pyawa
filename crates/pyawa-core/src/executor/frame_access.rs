//! **W10**：统一帧访问接口（引擎重写 seam）。
//!
//! 先收口 `step_*` 实际用到的栈／局部／挂起操作；`Frame` 先实现，后续 `LightFrame`
//! 复用同一套 `step_*`，而不是另写一套解释器。

use crate::{Frame, FrameError, Header};
use core::ptr::NonNull;

pub(crate) trait FrameAccess {
    fn pop(&self) -> Result<NonNull<Header>, FrameError>;
    fn pop_fast(&self) -> NonNull<Header>;
    fn peek(&self) -> Result<NonNull<Header>, FrameError>;
    fn peek_fast(&self) -> NonNull<Header>;
    fn peek_from_top(&self, index: usize) -> Result<NonNull<Header>, FrameError>;
    fn push(&self, value: NonNull<Header>) -> Result<(), FrameError>;
    fn instruction_pointer(&self) -> usize;
    fn suspension_matches(&self, opcode: u8, ip: usize) -> bool;
    fn begin_suspension(&self, opcode: u8, ip: usize, depth: u8);
    fn rewind_suspension_cursor(&self);
    fn arm_suspension(&self, armed: bool);
    fn finish_suspension(&self, instance: &crate::instance::Instance);
}

impl FrameAccess for Frame {
    fn pop(&self) -> Result<NonNull<Header>, FrameError> { Frame::pop(self) }
    fn pop_fast(&self) -> NonNull<Header> { Frame::pop_fast(self) }
    fn peek(&self) -> Result<NonNull<Header>, FrameError> { Frame::peek(self) }
    fn peek_fast(&self) -> NonNull<Header> { Frame::peek_fast(self) }
    fn peek_from_top(&self, index: usize) -> Result<NonNull<Header>, FrameError> {
        Frame::peek_from_top(self, index)
    }
    fn push(&self, value: NonNull<Header>) -> Result<(), FrameError> { Frame::push(self, value) }
    fn instruction_pointer(&self) -> usize { Frame::instruction_pointer(self) }
    fn suspension_matches(&self, opcode: u8, ip: usize) -> bool {
        Frame::suspension_matches(self, opcode, ip)
    }
    fn begin_suspension(&self, opcode: u8, ip: usize, depth: u8) {
        Frame::begin_suspension(self, opcode, ip, depth)
    }
    fn rewind_suspension_cursor(&self) { Frame::rewind_suspension_cursor(self) }
    fn arm_suspension(&self, armed: bool) { Frame::arm_suspension(self, armed) }
    fn finish_suspension(&self, instance: &crate::instance::Instance) {
        Frame::finish_suspension(self, instance)
    }
}
