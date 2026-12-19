// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P5c（round 320）**：`print(file=user_obj)` 的 `write` 挂起续点。

use core::ptr::NonNull;

use crate::instance::Instance;
use crate::{ExecError, Header};

pub(crate) struct PrintPlan {
    pub(crate) file: NonNull<Header>,
    /// 待写文本（本计划持有新引用；写出时移交 `write` 实参）。
    pub(crate) pieces: Vec<NonNull<Header>>,
    pub(crate) index: usize,
    pub(crate) flush: bool,
}

impl PrintPlan {
    pub(crate) fn for_each_ref(&self, visit: &mut dyn FnMut(*mut Header)) {
        visit(self.file.as_ptr());
        for piece in &self.pieces {
            visit(piece.as_ptr());
        }
    }
    pub(crate) fn release(self, instance: &Instance) {
        // SAFETY: 各引用由本计划持有。
        unsafe {
            instance.release_object(self.file.as_ptr());
            for piece in self.pieces {
                instance.release_object(piece.as_ptr());
            }
        }
    }
}

/// 依次写 `pieces`；脚本 `write` 经 `NativePlan::Print` 续跑。
pub fn print_with_file(
    instance: &Instance,
    file: NonNull<Header>,
    pieces: Vec<NonNull<Header>>,
    flush: bool,
) -> Result<(), ExecError> {
    // SAFETY: 调用方保证 file 存活。
    unsafe { instance.incref_object(file.as_ptr()) };
    let plan = PrintPlan { file, pieces, index: 0, flush };
    drive(instance, plan)
}

fn drive(instance: &Instance, mut plan: PrintPlan) -> Result<(), ExecError> {
    loop {
        if plan.index >= plan.pieces.len() {
            if plan.flush {
                if let Ok(Some(method)) = instance.attribute_optional_of(plan.file, "flush") {
                    let outcome = crate::executor::call::call_value(instance, method, &[], &[]);
                    instance.release(method);
                    if let Ok(value) = outcome {
                        // SAFETY: call_value 给新引用。
                        unsafe { instance.release_object(value.as_ptr()) };
                    }
                }
            }
            plan.release(instance);
            return Ok(());
        }
        let text = plan.pieces[plan.index];
        plan.index += 1;
        let Some(method) = instance.attribute_optional_of(plan.file, "write")? else {
            plan.release(instance);
            return Err(instance.raise_builtin_error("AttributeError", "'file' object has no attribute 'write'"));
        };
        let Some(caller) = instance.current_frame() else {
            instance.release(method);
            plan.release(instance);
            return Err(ExecError::Unsupported { opcode: 0, what: "print 缺少当前帧" });
        };
        // SAFETY: caller 正在执行本次 print 调用。
        let caller = unsafe { &*caller.as_ptr().cast::<crate::frame::Frame>() };
        caller.set_native_plan(crate::frame::NativePlan::Print(plan));
        caller.set_call_completion(crate::frame::CallCompletion::NativeChild);
        match crate::executor::call::call_callable(
            instance,
            method,
            None,
            vec![instance.retain(text)],
            Vec::new(),
            0,
        ) {
            Err(ExecError::DeferredScriptCall {
                frame,
                result_override,
                next_default,
                text_label,
                native_child: true,
            }) => {
                instance.release(method);
                return Err(ExecError::DeferredScriptCall {
                    frame,
                    result_override,
                    next_default,
                    text_label,
                    native_child: true,
                });
            }
            Err(error) => {
                instance.release(method);
                caller.clear_call_completion(instance);
                caller.clear_native_plan(instance);
                return Err(error);
            }
            Ok(value) => {
                // write 返回值忽略。
                unsafe { instance.release_object(value.as_ptr()) };
                instance.release(method);
                caller.clear_call_completion(instance);
                match caller.take_native_plan() {
                    Some(crate::frame::NativePlan::Print(next)) => plan = next,
                    _ => unreachable!("刚存 PrintPlan"),
                }
            }
        }
    }
}

/// driver 续跑：`write` 子帧返回（值忽略），继续下一段。
pub(crate) fn resume_print(
    instance: &Instance,
    plan: PrintPlan,
    raw: NonNull<Header>,
) -> Result<(), ExecError> {
    // SAFETY: raw 由 driver 交出。
    unsafe { instance.release_object(raw.as_ptr()) };
    drive(instance, plan)
}
