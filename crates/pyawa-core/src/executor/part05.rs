// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **显式帧栈驱动**（`PLAN §12.22` S2）：单次 `execute` 里脚本→脚本调用不再递归——
/// `call_callable` 把**准备完毕的帧**以 [`ExecError::DeferredScriptCall`] 交回，这里压栈继续
/// 跑；`RETURN` 时弹帧、把返回值压回父帧值栈；异常时逐帧弹、在**调用者的 `CALL` 偏移**上走
/// 它自己的异常表（与递归版的 `Err(Raised)` 上抛逐层同义，含逐帧 `traceback` 补链）。
/// **A-4 P2**：`__init__` 返回非 `None` 的参照报错
/// （`TypeError: __init__() should return None, not '<类型>'`）。
pub(crate) fn init_return_type_error(
    instance: &Instance,
    value: NonNull<Header>,
) -> ExecError {
    let name = instance.type_name(instance.type_of(value)).to_owned();
    instance.raise_builtin_error(
        "TypeError",
        &format!("__init__() should return None, not '{name}'"),
    )
}

/// **把异常派发进某一帧自己的异常表**（`pending_raise` 路径与 A-4 P2 的
/// `__init__` 返回非 `None` 路径共用；都按该帧最近一条指令的偏移 `call_offset`）。
impl crate::frame::NativePlan {
    /// **A-4 P5a-1b**：native 多步续跑的统一入口。`raw` 是子帧返回值新引用（本方法消费）。
    pub(crate) fn  resume(
        self,
        instance: &Instance,
        parent: &mut FrameSlot<'_>,
        raw: NonNull<Header>,
    ) -> crate::frame::NativeStep {
        let states = match self {
            crate::frame::NativePlan::Repr(states) => states,
            crate::frame::NativePlan::Sort(job) => {
                // 子帧返回 `right < left` 的 bool（或 NotImplemented ⇒ 有限回退到 order_of）。
                let pending = job
                    .state
                    .as_ref()
                    .and_then(|state| state.pending_keys());
                let outcome = if raw == instance.not_implemented() {
                    match pending {
                        Some((right_key, left_key)) => match instance.order_of(right_key, left_key) {
                            Ok(Some(core::cmp::Ordering::Less)) => Ok(true),
                            Ok(Some(_)) => Ok(false),
                            Ok(None) => Err(instance.raise_builtin_error(
                                "TypeError",
                                &format!(
                                    "'<' not supported between instances of '{}' and '{}'",
                                    instance.type_name(instance.type_of(right_key)),
                                    instance.type_name(instance.type_of(left_key))
                                ),
                            )),
                            Err(error) => Err(error),
                        },
                        None => Err(instance.raise_builtin_error(
                            "SystemError",
                            "sort 挂起缺少比较对",
                        )),
                    }
                } else {
                    instance.truthiness_of(raw)
                };
                // SAFETY: raw 归驱动归还。
                unsafe { instance.release_object(raw.as_ptr()) };
                let decision = match outcome {
                    Ok(decision) => decision,
                    Err(error) => {
                        job.release(instance);
                        return native_error_step(instance, parent, error);
                    }
                };
                return match crate::builtin_objects::key_store::drive_sort(
                    instance, job, Some(decision),
                ) {
                    Ok(value) => crate::frame::NativeStep::Done(value),
                    Err(ExecError::DeferredScriptCall {
                        frame,
                        result_override,
                        next_default,
                        text_label,
                        native_child: true,
                    }) => crate::frame::NativeStep::Child {
                        frame,
                        override_result: result_override,
                        next_default,
                        text_label,
                    },
                    Err(error) => native_error_step(instance, parent, error),
                };
            }
            crate::frame::NativePlan::ChainNext { plan, default } => {
                return match crate::executor::iter_advance::resume_next_filterlike(
                    instance, plan, default, raw,
                ) {
                    Ok(value) => crate::frame::NativeStep::Done(value),
                    Err(ExecError::DeferredScriptCall {
                        frame,
                        result_override,
                        next_default,
                        text_label,
                        native_child: true,
                    }) => crate::frame::NativeStep::Child {
                        frame,
                        override_result: result_override,
                        next_default,
                        text_label,
                    },
                    Err(error) => native_error_step(instance, parent, error),
                };
            }
            crate::frame::NativePlan::DictUpdate(plan) => {
                return match crate::builtin::dict::resume_dict_update(instance, plan, raw) {
                    Ok(value) => crate::frame::NativeStep::Done(value),
                    Err(ExecError::DeferredScriptCall {
                        frame,
                        result_override,
                        next_default,
                        text_label,
                        native_child: true,
                    }) => crate::frame::NativeStep::Child {
                        frame,
                        override_result: result_override,
                        next_default,
                        text_label,
                    },
                    Err(error) => native_error_step(instance, parent, error),
                };
            }
            crate::frame::NativePlan::Print(plan) => {
                return match crate::executor::print_plan::resume_print(instance, plan, raw) {
                    Ok(()) => crate::frame::NativeStep::Done(
                        instance.retain(instance.singletons().none()),
                    ),
                    Err(ExecError::DeferredScriptCall {
                        frame,
                        result_override,
                        next_default,
                        text_label,
                        native_child: true,
                    }) => crate::frame::NativeStep::Child {
                        frame,
                        override_result: result_override,
                        next_default,
                        text_label,
                    },
                    Err(error) => native_error_step(instance, parent, error),
                };
            }
            crate::frame::NativePlan::Key(plan) => {
                return match crate::builtin_objects::key_store::advance_key_plan(
                    instance, plan, Some(raw),
                ) {
                    Ok(value) => crate::frame::NativeStep::Done(value),
                    Err(ExecError::DeferredScriptCall {
                        frame,
                        result_override,
                        next_default,
                        text_label,
                        native_child: true,
                    }) => crate::frame::NativeStep::Child {
                        frame,
                        override_result: result_override,
                        next_default,
                        text_label,
                    },
                    Err(error) => native_error_step(instance, parent, error),
                };
            }
        };
        // 先校验元素返回值（失败也要清 worklist：释放容器/摘 guard）。
        let text = match crate::builtin_objects::repr_worklist::repr_value_text(instance, raw) {
            Ok(text) => text,
            Err(error) => {
                for state in states {
                    state.release(instance);
                }
                return native_error_step(instance, parent, error);
            }
        };
        let mut states = states;
        let mut text = text;
        loop {
            match crate::builtin_objects::repr_worklist::continue_worklist(
                instance, states, text,
            ) {
                Ok(crate::builtin_objects::repr_worklist::ReprContinuation::Done(done)) => {
                    parent.frame.get().finish_suspension(instance);
                    return crate::frame::NativeStep::Done(instance.new_str(&done));
                }
                Ok(crate::builtin_objects::repr_worklist::ReprContinuation::NeedChild {
                    states: next,
                    dunder,
                    this,
                }) => {
                    parent
                        .frame
                        .get()
                        .set_native_plan(crate::frame::NativePlan::Repr(next));
                    parent
                        .frame
                        .get()
                        .set_call_completion(crate::frame::CallCompletion::NativeChild);
                    match crate::executor::call::call_callable(
                        instance,
                        dunder,
                        this,
                        Vec::new(),
                        Vec::new(),
                        0,
                    ) {
                        Err(ExecError::DeferredScriptCall {
                            frame: next_frame,
                            result_override,
                            next_default,
                            text_label,
                            native_child: true,
                        }) => {
                            return crate::frame::NativeStep::Child {
                                frame: next_frame,
                                override_result: result_override,
                                next_default,
                                text_label,
                            };
                        }
                        Err(error) => {
                            parent.frame.get().clear_call_completion(instance);
                            parent.frame.get().clear_native_plan(instance);
                            return native_error_step(instance, parent, error);
                        }
                        Ok(value) => {
                            parent.frame.get().clear_call_completion(instance);
                            let next_text =
                                match crate::builtin_objects::repr_worklist::repr_value_text(
                                    instance, value,
                                ) {
                                    Ok(text) => text,
                                    Err(error) => {
                                        parent.frame.get().clear_native_plan(instance);
                                        return native_error_step(instance, parent, error);
                                    }
                                };
                            text = next_text;
                            let plan = parent
                                .frame
                                .get()
                                .take_native_plan()
                                .expect("刚存过");
                            states = match plan {
                                crate::frame::NativePlan::Repr(states) => states,
                                crate::frame::NativePlan::Key(_)
                                | crate::frame::NativePlan::Sort(_)
                                | crate::frame::NativePlan::ChainNext { .. }
                                    | crate::frame::NativePlan::Print(_)
                                    | crate::frame::NativePlan::DictUpdate(_) => {
                                    unreachable!("repr path 不会拿到 Key/SortPlan")
                                }
                            };
                        }
                    }
                }
                Err(error) => {
                    parent.frame.get().clear_native_plan(instance);
                    return native_error_step(instance, parent, error);
                }
            }
        }
    }
}

/// **A-4 P5a-1b**：把续跑里的异常按"父帧异常表 → pending_raise"统一成 [`NativeStep`]。
pub(crate) fn native_error_step(
    instance: &Instance,
    parent: &mut FrameSlot<'_>,
    error: ExecError,
) -> crate::frame::NativeStep {
    match dispatch_into_parent(instance, parent, error) {
        Ok(None) => crate::frame::NativeStep::Handled,
        Ok(Some(exception)) => crate::frame::NativeStep::Error(ExecError::Raised { exception }),
        Err(other) => crate::frame::NativeStep::Error(other),
    }
}

/// **A-4 P4b-2**：把子帧异常派发进父帧；返回 `Some(异常)` 表示父帧也没接住、要继续上抛。
pub(crate) fn dispatch_into_parent(
    instance: &Instance,
    parent: &mut FrameSlot<'_>,
    error: ExecError,
) -> Result<Option<crate::raise_guard::RaiseRef>, ExecError> {
    match error {
        ExecError::Raised { exception } => match dispatch_into_frame(instance, parent, exception) {
            Ok(()) => Ok(None),
            Err(ExecError::Raised { exception }) => Ok(Some(exception)),
            Err(other) => Err(other),
        },
        other => Err(other),
    }
}

pub(crate) fn dispatch_into_frame(
    instance: &Instance,
    slot: &mut FrameSlot<'_>,
    exception: crate::raise_guard::RaiseRef,
) -> Result<(), ExecError> {
    let code_header = slot
        .frame
        .get()
        .code()
        .expect("BC-42：帧必须持有 code object");
    // SAFETY: 帧持有 code object 的引用，帧在本槽存活期间有效。
    let code: &CodeObject = unsafe { &*code_header.as_ptr().cast::<CodeObject>() };
    let offset = slot.call_offset;
    runtime::attach_traceback(instance, exception.get());
    dispatch_raise(
        instance,
        slot.frame.get(),
        code.exceptiontable(),
        offset * 2,
        exception,
        &mut slot.decoder,
    )
}

