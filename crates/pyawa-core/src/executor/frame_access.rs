//! **W10**：统一帧访问接口（引擎重写 seam）。
//!
//! 先收口 `step_*` 实际用到的栈／局部／挂起操作；`Frame` 先实现，后续 `LightFrame`
//! 复用同一套 `step_*`，而不是另写一套解释器。

use crate::{Frame, FrameError, Header};
use core::ptr::NonNull;

#[allow(dead_code)]
pub(crate) trait FrameAccess {
    fn pop(&self) -> Result<NonNull<Header>, FrameError>;
    fn pop_fast(&self) -> NonNull<Header>;
    fn peek(&self) -> Result<NonNull<Header>, FrameError>;
    fn peek_fast(&self) -> NonNull<Header>;
    fn peek_from_top(&self, index: usize) -> Result<NonNull<Header>, FrameError>;
    fn push(&self, value: NonNull<Header>) -> Result<(), FrameError>;
    fn local(&self, slot: usize) -> Result<Option<NonNull<Header>>, FrameError>;
    fn local_plain(&self, slot: usize) -> Option<NonNull<Header>>;
    fn slot_kind(&self, slot: usize) -> crate::code::SlotKind;
    fn replace_local_same(&self, slot: usize, value: NonNull<Header>) -> Result<(), FrameError>;
    fn trace_active(&self) -> bool;
    fn has_suspension(&self) -> bool;
    fn set_local(&self, slot: usize, value: Option<NonNull<Header>>) -> Result<Option<NonNull<Header>>, FrameError>;
    fn has_cells(&self) -> bool;
    fn cell(&self, slot: usize) -> Result<Option<NonNull<Header>>, FrameError>;
    fn set_cell(&self, slot: usize, value: Option<NonNull<Header>>) -> Result<Option<NonNull<Header>>, FrameError>;
    fn namespace(&self) -> Option<NonNull<Header>>;
    fn effective_globals(&self) -> Option<NonNull<Header>>;
    fn globals(&self) -> Option<NonNull<Header>>;
    fn set_deferred_target(&self, target: Option<NonNull<Header>>);
    fn swap_from_top(&self, index: usize) -> Result<(), FrameError>;
    fn clear_call_completion(&self, instance: &crate::instance::Instance);
    fn set_call_completion(&self, mode: crate::frame::CallCompletion);
    fn set_suspended_yield_from(&self, suspended: bool);
    fn suspend(&self) -> Result<(), FrameError>;
    fn attr_cache_entry(&self, offset: usize) -> crate::frame::AttrCacheEntry;
    fn set_attr_cache_entry(&self, offset: usize, entry: crate::frame::AttrCacheEntry);
    fn stack_get(&self, index: usize) -> Option<NonNull<Header>>;
    fn stack_len(&self) -> usize;
    fn stack_snapshot(&self) -> Vec<NonNull<Header>>;
    fn code(&self) -> Option<NonNull<Header>>;
    fn frame_header(&self) -> Option<NonNull<Header>>;
    fn set_instruction_pointer(&self, offset: usize);
    fn depth(&self) -> usize;
    fn instruction_pointer(&self) -> usize;
    fn suspension_matches(&self, opcode: u8, ip: usize) -> bool;
    fn begin_suspension(&self, opcode: u8, ip: usize, depth: u8);
    fn rewind_suspension_cursor(&self);
    fn arm_suspension(&self, armed: bool);
    fn finish_suspension(&self, instance: &crate::instance::Instance);
    fn set_capture_stop_iteration(&self, capture: bool);
    fn set_yield_from_return_target(&self, target: usize);
    fn take_suspension_exception(&self) -> Option<NonNull<Header>>;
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
    fn local(&self, slot: usize) -> Result<Option<NonNull<Header>>, FrameError> { Frame::local(self, slot) }
    fn local_plain(&self, slot: usize) -> Option<NonNull<Header>> { Frame::local_plain(self, slot) }
    fn slot_kind(&self, slot: usize) -> crate::code::SlotKind { Frame::slot_kind(self, slot) }
    fn replace_local_same(&self, slot: usize, value: NonNull<Header>) -> Result<(), FrameError> {
        Frame::replace_local_same(self, slot, value)
    }
    fn trace_active(&self) -> bool { Frame::trace_active(self) }
    fn has_suspension(&self) -> bool { Frame::has_suspension(self) }
    fn set_local(&self, slot: usize, value: Option<NonNull<Header>>) -> Result<Option<NonNull<Header>>, FrameError> {
        Frame::set_local(self, slot, value)
    }
    fn has_cells(&self) -> bool { Frame::has_cells(self) }
    fn cell(&self, slot: usize) -> Result<Option<NonNull<Header>>, FrameError> { Frame::cell(self, slot) }
    fn set_cell(&self, slot: usize, value: Option<NonNull<Header>>) -> Result<Option<NonNull<Header>>, FrameError> {
        Frame::set_cell(self, slot, value)
    }
    fn namespace(&self) -> Option<NonNull<Header>> { Frame::namespace(self) }
    fn effective_globals(&self) -> Option<NonNull<Header>> { Frame::effective_globals(self) }
    fn globals(&self) -> Option<NonNull<Header>> { Frame::globals(self) }
    fn set_deferred_target(&self, target: Option<NonNull<Header>>) { Frame::set_deferred_target(self, target) }
    fn swap_from_top(&self, index: usize) -> Result<(), FrameError> { Frame::swap_from_top(self, index) }
    fn clear_call_completion(&self, instance: &crate::instance::Instance) { Frame::clear_call_completion(self, instance) }
    fn set_call_completion(&self, mode: crate::frame::CallCompletion) { Frame::set_call_completion(self, mode) }
    fn set_suspended_yield_from(&self, suspended: bool) { Frame::set_suspended_yield_from(self, suspended) }
    fn suspend(&self) -> Result<(), FrameError> { Frame::suspend(self) }
    fn attr_cache_entry(&self, offset: usize) -> crate::frame::AttrCacheEntry {
        Frame::attr_cache_entry(self, offset)
    }
    fn set_attr_cache_entry(&self, offset: usize, entry: crate::frame::AttrCacheEntry) {
        Frame::set_attr_cache_entry(self, offset, entry)
    }
    fn stack_get(&self, index: usize) -> Option<NonNull<Header>> {
        self.stack.borrow().get(index).copied()
    }
    fn stack_len(&self) -> usize { self.stack.borrow().len() }
    fn stack_snapshot(&self) -> Vec<NonNull<Header>> { Frame::stack_snapshot(self) }
    fn code(&self) -> Option<NonNull<Header>> { Frame::code(self) }
    fn frame_header(&self) -> Option<NonNull<Header>> { Some(NonNull::from(self).cast::<Header>()) }
    fn set_instruction_pointer(&self, offset: usize) { Frame::set_instruction_pointer(self, offset) }
    fn depth(&self) -> usize { Frame::depth(self) }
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
    fn set_capture_stop_iteration(&self, capture: bool) { Frame::set_capture_stop_iteration(self, capture) }
    fn set_yield_from_return_target(&self, target: usize) { Frame::set_yield_from_return_target(self, target) }
    fn take_suspension_exception(&self) -> Option<NonNull<Header>> { Frame::take_suspension_exception(self) }
}
