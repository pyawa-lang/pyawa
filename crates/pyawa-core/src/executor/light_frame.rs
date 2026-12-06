#![allow(dead_code)]
//! **W10**：不含 PyObject 的轻量执行帧（FrameAccess 的第二个实现）。
//!
//! 目前只实现 Step 需要的核心访问；挂起/生成器钩子是 `unimplemented!()`，
//! 因为 `execute_engine` 只在明确不挂起的 opcode 子集上使用它。

use crate::executor::frame_access::FrameAccess;
use crate::frame::{AttrCacheEntry, FrameError, ValueStack};
use crate::instance::Instance;
use crate::Header;
use core::cell::{Cell, RefCell};
use core::ptr::NonNull;

pub(crate) struct LightFrame {
    code: NonNull<Header>,
    locals: RefCell<Vec<Option<NonNull<Header>>>>,
    stack: RefCell<ValueStack>,
    stacksize: usize,
    cells: RefCell<Vec<Option<NonNull<Header>>>>,
    attr_cache: RefCell<Vec<AttrCacheEntry>>,
    namespace: Option<NonNull<Header>>,
    globals: Option<NonNull<Header>>,
    ip: Cell<usize>,
}

impl LightFrame {
    /// 释放帧持有的 locals/stack/cells 引用，并归还三个缓冲。
    pub(crate) fn finish(
        &self,
        instance: &Instance,
    ) -> (
        Vec<Option<NonNull<Header>>>,
        Vec<NonNull<Header>>,
        Vec<Option<NonNull<Header>>>,
    ) {
        let mut locals = self.locals.borrow_mut();
        for slot in locals.iter_mut() {
            if let Some(value) = slot.take() {
                // SAFETY: 局部槽持有该引用。
                unsafe { instance.release_object(value.as_ptr()) };
            }
        }
        let mut cells = self.cells.borrow_mut();
        for cell in cells.iter_mut() {
            if let Some(value) = cell.take() {
                // SAFETY: cell 槽持有该引用。
                unsafe { instance.release_object(value.as_ptr()) };
            }
        }
        let stack = core::mem::take(&mut *self.stack.borrow_mut()).into_vec();
        for value in &stack {
            // SAFETY: 栈持有该引用。
            unsafe { instance.release_object(value.as_ptr()) };
        }
        let locals = core::mem::take(&mut *locals);
        let cells = core::mem::take(&mut *cells);
        (locals, stack, cells)
    }

    pub(crate) fn new(
        code: NonNull<Header>,
        locals: Vec<Option<NonNull<Header>>>,
        stack: Vec<NonNull<Header>>,
        cells: Vec<Option<NonNull<Header>>>,
        stacksize: usize,
        namespace: Option<NonNull<Header>>,
        globals: Option<NonNull<Header>>,
    ) -> Self {
        Self {
            code,
            locals: RefCell::new(locals),
            stack: RefCell::new(ValueStack::from_vec(stack)),
            stacksize,
            cells: RefCell::new(cells),
            attr_cache: RefCell::new(Vec::new()),
            namespace,
            globals,
            ip: Cell::new(0),
        }
    }
}

fn empty_cache() -> AttrCacheEntry {
    AttrCacheEntry {
        kind: 0,
        type_address: 0,
        type_version: 0,
        mapping_address: 0,
        mapping_version: 0,
        position: 0,
    }
}

impl FrameAccess for LightFrame {
    fn pop(&self) -> Result<NonNull<Header>, FrameError> {
        self.stack.borrow_mut().pop().ok_or(FrameError::StackUnderflow)
    }
    fn pop_fast(&self) -> NonNull<Header> {
        self.stack.borrow_mut().pop().expect("有效字节码不会下溢")
    }
    fn peek(&self) -> Result<NonNull<Header>, FrameError> {
        self.stack.borrow().last().copied().ok_or(FrameError::StackUnderflow)
    }
    fn peek_fast(&self) -> NonNull<Header> {
        *self.stack.borrow().last().expect("有效字节码不会空读")
    }
    fn peek_from_top(&self, index: usize) -> Result<NonNull<Header>, FrameError> {
        let stack = self.stack.borrow();
        if index == 0 || index > stack.len() {
            return Err(FrameError::StackUnderflow);
        }
        Ok(stack[stack.len() - index])
    }
    fn push(&self, value: NonNull<Header>) -> Result<(), FrameError> {
        let mut stack = self.stack.borrow_mut();
        if stack.len() >= self.stacksize {
            return Err(FrameError::StackOverflow { capacity: self.stacksize });
        }
        stack.push(value);
        Ok(())
    }
    fn stack_get(&self, index: usize) -> Option<NonNull<Header>> {
        self.stack.borrow().get(index).copied()
    }
    fn stack_len(&self) -> usize { self.stack.borrow().len() }
    fn stack_snapshot(&self) -> Vec<NonNull<Header>> { self.stack.borrow().snapshot() }
    fn instruction_pointer(&self) -> usize { self.ip.get() }
    fn depth(&self) -> usize { 0 }
    fn code(&self) -> Option<NonNull<Header>> { Some(self.code) }
    fn frame_header(&self) -> Option<NonNull<Header>> { None }
    fn set_instruction_pointer(&self, offset: usize) { self.ip.set(offset); }
    fn local(&self, slot: usize) -> Result<Option<NonNull<Header>>, FrameError> {
        self.locals
            .borrow()
            .get(slot)
            .copied()
            .ok_or(FrameError::SlotOutOfRange { slot, count: self.locals.borrow().len(), site: "LightFrame::local" })
    }
    fn local_plain(&self, slot: usize) -> Option<NonNull<Header>> {
        self.locals.borrow().get(slot).copied().flatten()
    }
    fn slot_kind(&self, _slot: usize) -> crate::code::SlotKind { crate::code::SlotKind::Local }
    fn replace_local_same(&self, slot: usize, value: NonNull<Header>) -> Result<(), FrameError> {
        let mut locals = self.locals.borrow_mut();
        let count = locals.len();
        let target = locals.get_mut(slot).ok_or(FrameError::SlotOutOfRange { slot, count, site: "LightFrame::replace_local_same" })?;
        *target = Some(value);
        Ok(())
    }
    fn trace_active(&self) -> bool { false }
    fn has_suspension(&self) -> bool { false }
    fn set_local(&self, slot: usize, value: Option<NonNull<Header>>) -> Result<Option<NonNull<Header>>, FrameError> {
        let mut locals = self.locals.borrow_mut();
        let target = locals.get_mut(slot).ok_or(FrameError::SlotOutOfRange { slot, count: self.locals.borrow().len(), site: "LightFrame::set_local" })?;
        Ok(core::mem::replace(target, value))
    }
    fn has_cells(&self) -> bool { !self.cells.borrow().is_empty() }
    fn cell(&self, slot: usize) -> Result<Option<NonNull<Header>>, FrameError> {
        self.cells.borrow().get(slot).copied().ok_or(FrameError::SlotOutOfRange { slot, count: self.cells.borrow().len(), site: "LightFrame::cell" })
    }
    fn set_cell(&self, slot: usize, value: Option<NonNull<Header>>) -> Result<Option<NonNull<Header>>, FrameError> {
        let mut cells = self.cells.borrow_mut();
        let target = cells.get_mut(slot).ok_or(FrameError::SlotOutOfRange { slot, count: self.cells.borrow().len(), site: "LightFrame::set_cell" })?;
        Ok(core::mem::replace(target, value))
    }
    fn namespace(&self) -> Option<NonNull<Header>> { self.namespace }
    fn effective_globals(&self) -> Option<NonNull<Header>> {
        self.globals.or(self.namespace)
    }
    fn globals(&self) -> Option<NonNull<Header>> { self.globals }
    fn attr_cache_entry(&self, offset: usize) -> AttrCacheEntry {
        self.attr_cache.borrow().get(offset).copied().unwrap_or_else(empty_cache)
    }
    fn set_attr_cache_entry(&self, offset: usize, entry: AttrCacheEntry) {
        let mut cache = self.attr_cache.borrow_mut();
        if cache.len() <= offset {
            cache.resize(offset + 1, empty_cache());
        }
        cache[offset] = entry;
    }
    fn suspension_matches(&self, _opcode: u8, _ip: usize) -> bool { false }
    fn begin_suspension(&self, _opcode: u8, _ip: usize, _depth: u8) {
        unimplemented!("LightFrame 不执行挂起 opcode")
    }
    fn rewind_suspension_cursor(&self) {}
    fn arm_suspension(&self, _armed: bool) {}
    fn finish_suspension(&self, _instance: &Instance) {}
    fn set_capture_stop_iteration(&self, _capture: bool) { unimplemented!() }
    fn set_yield_from_return_target(&self, _target: usize) { unimplemented!() }
    fn take_suspension_exception(&self) -> Option<NonNull<Header>> { unimplemented!() }
    fn set_deferred_target(&self, _target: Option<NonNull<Header>>) {}
    fn swap_from_top(&self, index: usize) -> Result<(), FrameError> {
        let mut stack = self.stack.borrow_mut();
        let len = stack.len();
        if index == 0 || index > len { return Err(FrameError::StackUnderflow); }
        let a = len - 1;
        let b = len - index;
        stack.swap(a, b);
        Ok(())
    }
    fn clear_call_completion(&self, _instance: &Instance) {}
    fn set_call_completion(&self, _mode: crate::frame::CallCompletion) { unimplemented!() }
    fn set_suspended_yield_from(&self, _suspended: bool) { unimplemented!() }
    fn suspend(&self) -> Result<(), FrameError> { unimplemented!() } 
}
