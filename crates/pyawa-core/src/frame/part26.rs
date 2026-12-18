// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `BC-46`／`OM-20` ②：交出并释放帧持有的全部引用（`OM-21`：逐个释放，不递归）。
pub(crate) unsafe fn frame_clear(ptr: *mut Header, instance: &Instance) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let frame = unsafe { &*ptr.cast::<Frame>() };
    // **形参槽不归本帧所有** ✓（第 231 轮试 ✗）：实参的栈槽由 `CALL` 分支持有、调用后由它释放 ✓，
    // 帧只用它们 ✓ ⇒ 清帧时**跳过前 `argcount` 个槽** ✓（否则会把已被调用方释放的指针再放一次 ✗）。
    let code_header = *frame.code.borrow();
    let param_slots = code_header
        .map(|c| unsafe { &*c.as_ptr().cast::<crate::code::CodeObject>() }.argcount())
        .unwrap_or(0);

    if let Some(exception) = frame.pending_raise.borrow_mut().take() {
        // SAFETY: 这份引用由帧持有。
        unsafe { instance.release_object(exception.as_ptr()) };
    }
    if let Some(parent) = frame.f_back.borrow_mut().take() {
        // SAFETY: 这份引用由帧持有。
        unsafe { instance.release_object(parent.as_ptr()) };
    }
    if let Some(generator) = frame.generator.borrow_mut().take() {
        // SAFETY: 这份引用由帧持有。
        unsafe { instance.release_object(generator.as_ptr()) };
    }
    if let Some(globals) = frame.globals.borrow_mut().take() {
        // SAFETY: 这份引用由帧持有。
        unsafe { instance.release_object(globals.as_ptr()) };
    }
    if let Some(namespace) = frame.namespace.borrow_mut().take() {
        // SAFETY: 同上。
        unsafe { instance.release_object(namespace.as_ptr()) };
    }
    // **形参所有权**（round 98 起默认）：帧拥有前 `argcount` 个槽 ⇒ 全部释放 ✓；
    // 应急回退 `PYAWA_FRAME_OWN=0` ⇒ 维持旧模型（形参槽只清空、不释放 ✓）。
    let own_params = crate::instance::frame_own_params();
    for (index, slot) in frame.locals_mut().iter_mut().enumerate() {
        if index < param_slots && !own_params {
            // 形参槽：所有权在调用方（`CALL`）一侧 ✓ ⇒ 这里只清空、不释放 ✓。
            *slot = None;
            continue;
        }
        if let Some(value) = slot.take() {
            // **先查活表** ✓（第 273 轮）：帧槽里的悬垂指针要在**被释放前**抓住 ✓。
            if crate::diag::dangling_mode() {
                instance.assert_live(value, &format!("帧槽 {index}"));
            }
            // SAFETY: 同上。
            unsafe { instance.release_object(value.as_ptr()) };
        }
    }
    let locals_buffer = core::mem::take(frame.locals_mut());
    let mut stack_buffer = core::mem::take(frame.stack_mut());
    for value in &stack_buffer {
        value.drop_owned(instance);
    }
    stack_buffer.clear();
    let cells_buffer = core::mem::take(&mut *frame.cells.borrow_mut());
    for slot in &cells_buffer {
        if let Some(value) = slot {
            // SAFETY: 同上。
            unsafe { instance.release_object(value.as_ptr()) };
        }
    }
    if let Some(point) = frame.resume.borrow_mut().take() {
        for value in point.stack {
            value.drop_owned(instance);
        }
    }
    // **A-2b**：委托链状态只在挂起态有意义；清帧时归零（无引用可还，纯卫生）。
    frame.suspended_yield_from.set(false);
    frame.yield_from_return_target.set(0);
    // **A-4 P0**：续点 `memo` 的引用要归还；延迟目标只是借用。
    frame.finish_suspension(instance);
    frame.deferred_target.set(None);
    frame.native_plan_armed.set(false);
    // **A-4 P2/P3**：未消费的完成模式（`Override`／`NextDefault`）也要归还。
    if let Some(mode) = frame.call_completion.borrow_mut().take() {
        match mode {
            CallCompletion::Override(value) | CallCompletion::NextDefault(value) => {
                // SAFETY: 这份由本帧持有。
                unsafe { instance.release_object(value.as_ptr()) };
            }
            CallCompletion::Result | CallCompletion::Text(_) | CallCompletion::NativeChild => {}
        }
    }
    if let Some(code) = code_header {
        // SAFETY: 帧仍持有一份 code 引用，code 存活。
        let code_object = unsafe { &*code.as_ptr().cast::<crate::code::CodeObject>() };
        code_object.return_frame_buffers(locals_buffer, stack_buffer, cells_buffer);
    }
    if let Some(code) = frame.code.borrow_mut().take() {
        // SAFETY: 该引用由本帧持有，这里交还一份。
        unsafe { instance.release_object(code.as_ptr()) };
    }
}

