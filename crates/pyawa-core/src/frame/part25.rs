// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `BC-46`／`OM-40`：列出帧直接持有的全部引用。
pub(crate) unsafe fn frame_traverse(ptr: *mut Header, visit: &mut dyn FnMut(*mut Header)) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let frame = unsafe { &*ptr.cast::<Frame>() };
    if let Some(code) = frame.code() {
        visit(code.as_ptr());
    }
    if let Some(namespace) = frame.namespace() {
        visit(namespace.as_ptr());
    }
    if let Some(globals) = frame.globals() {
        visit(globals.as_ptr());
    }
    if let Some(exception) = *frame.pending_raise.borrow() {
        visit(exception.as_ptr());
    }
    if let Some(parent) = *frame.f_back.borrow() {
        visit(parent.as_ptr());
    }
    for slot in frame.locals_ref().iter() {
        if let Some(value) = slot {
            visit(value.as_ptr());
        }
    }
    for value in frame.stack_ref().iter() {
        if let Some(ptr) = value.as_ptr() {
            visit(ptr.as_ptr());
        }
    }
    for slot in frame.cells.borrow().iter() {
        if let Some(value) = slot {
            visit(value.as_ptr());
        }
    }
    if let Some(point) = frame.resume.borrow().as_ref() {
        for value in &point.stack {
            if let Some(ptr) = value.as_ptr() {
                visit(ptr.as_ptr());
            }
        }
    }
    // **A-4 P0**：挂起续点的 `memo` 是本帧持有的引用 ⇒ 必须是 GC root。
    if let Some(state) = frame.suspension.borrow().as_ref() {
        for value in &state.memo {
            visit(value.as_ptr());
        }
        if let Some(exception) = state.pending_exception {
            visit(exception.as_ptr());
        }
        if let Some(plan) = state.native_plan.as_ref() {
            plan.for_each_ref(visit);
        }
        if let Some(plan) = state.chain_plan.as_ref() {
            plan.for_each_ref(visit);
        }
    }
    // **A-4 P2/P3**：未消费的完成模式（`Override`／`NextDefault`）也是本帧持有的引用。
    match frame.call_completion.borrow().as_ref() {
        Some(CallCompletion::Override(value)) | Some(CallCompletion::NextDefault(value)) => {
            visit(value.as_ptr())
        }
        _ => {}
    }
}

