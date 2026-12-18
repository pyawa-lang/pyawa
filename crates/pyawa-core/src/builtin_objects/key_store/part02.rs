// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **A-4 P5b-2b**：SortState＋剩余 KeyStore 的唯一所有权包（GC/清理只有这一处）。
pub(crate) struct SortJob {
    pub(crate) state: Option<SortState>,
    pub(crate) rest: Option<KeyStore>,
    pub(crate) epilogue: Option<SortEpilogue>,
    pub(crate) pending: Option<(NonNull<Header>, NonNull<Header>)>,
}

impl SortJob {
    pub(crate) fn for_each_ref(&self, visit: &mut dyn FnMut(*mut Header)) {
        if let Some(state) = self.state.as_ref() {
            state.for_each_ref(visit);
        }
        if let Some(rest) = self.rest.as_ref() {
            rest.for_each_ref(visit);
        }
    }

    pub(crate) fn release(mut self, instance: &Instance) {
        if let Some(state) = self.state.take() {
            state.release(instance);
        }
        if let Some(rest) = self.rest.take() {
            rest.release(instance);
        }
    }
}

impl KeyStore {
    /// **A-4 P5b-2b**：keys 移进 SortState，items/list/reverse 留在 `rest`；比较可挂起。
    pub fn sort_suspending(
        mut self,
        instance: &Instance,
        epilogue: SortEpilogue,
    ) -> Result<NonNull<Header>, crate::ExecError> {
        let keys = core::mem::take(&mut self.keys);
        if keys.len() < 2 {
            // 小数组不建 SortState：keys 回到 KeyStore，由 epilogue 的消费/释放路径统一回账。
            self.keys = keys;
            let perm: Vec<usize> = (0..self.items.len()).collect();
            return epilogue(instance, self, perm);
        }
        let reverse = self.reverse;
        let job = SortJob {
            state: Some(SortState::new(keys, reverse)),
            rest: Some(self),
            epilogue: Some(epilogue),
            pending: None,
        };
        drive_sort(instance, job, None)
    }
}

pub(crate) fn drive_sort(
    instance: &Instance,
    mut job: SortJob,
    mut decision: Option<bool>,
) -> Result<NonNull<Header>, crate::ExecError> {
    loop {
        let state = job.state.take().expect("sort 状态只在驱动里");
        match advance_sort(instance, state, decision) {
            Ok(SortStep::Done(perm)) => {
                let epilogue = job.epilogue.take().expect("epilogue 只调一次");
                let rest = job.rest.take().expect("rest 在");
                return epilogue(instance, rest, perm);
            }
            Ok(SortStep::NeedChild {
                state,
                dunder,
                this,
                right_key,
                left_key,
            }) => {
                job.state = Some(*state);
                job.pending = Some((right_key, left_key));
                let Some(caller) = instance.current_frame() else {
                    // 非 execute 路径：退回原生 order_of，避免半挂起。
                    let ordering = instance.order_of(right_key, left_key);
                    job.state = None;
                    let decision = match ordering {
                        Ok(Some(Ordering::Less)) => true,
                        Ok(Some(_)) => false,
                        Ok(None) => {
                            job.release(instance);
                            return Err(instance.raise_builtin_error(
                                "TypeError",
                                &format!(
                                    "'<' not supported between instances of '{}' and '{}'",
                                    instance.type_name(instance.type_of(right_key)),
                                    instance.type_name(instance.type_of(left_key))
                                ),
                            ));
                        }
                        Err(error) => {
                            job.release(instance);
                            return Err(error);
                        }
                    };
                    // 没有 caller 时 advance 已消费 state；这里直接重启一个等价 job 不现实，
                    // 该路径只在 embed 无帧调用出现（P5b-2b 只保证 execute 路径）。
                    let _ = decision;
                    return Err(instance.raise_builtin_error(
                        "RuntimeError",
                        "sort compare suspension 需要 execute 帧",
                    ));
                };
                // SAFETY: 当前帧存活。
                let caller = unsafe { &*caller.as_ptr().cast::<crate::frame::Frame>() };
                caller.set_native_plan(crate::frame::NativePlan::Sort(job));
                caller.set_call_completion(crate::frame::CallCompletion::NativeChild);
                match crate::executor::call::call_callable(
                    instance,
                    dunder,
                    Some(this),
                    vec![instance.retain(left_key)],
                    Vec::new(),
                    0,
                ) {
                    Err(crate::ExecError::DeferredScriptCall {
                        frame,
                        result_override,
                        next_default,
                        text_label,
                        native_child: true,
                    }) => return Err(crate::ExecError::DeferredScriptCall {
                        frame,
                        result_override,
                        next_default,
                        text_label,
                        native_child: true,
                    }),
                    Err(error) => {
                        caller.clear_call_completion(instance);
                        caller.clear_native_plan(instance);
                        return Err(error);
                    }
                    Ok(value) => {
                        caller.clear_call_completion(instance);
                        let mut job = match caller.take_native_plan() {
                            Some(crate::frame::NativePlan::Sort(job)) => job,
                            _ => unreachable!("刚存 SortJob"),
                        };
                        let (right_key, left_key) = job.pending.take().expect("刚存过");
                        let truthy = if value == instance.not_implemented() {
                            match instance.order_of(right_key, left_key) {
                                Ok(Some(Ordering::Less)) => true,
                                Ok(Some(_)) => false,
                                Ok(None) => {
                                    // SAFETY: value 归本函数归还。
                                    unsafe { instance.release_object(value.as_ptr()) };
                                    job.release(instance);
                                    return Err(instance.raise_builtin_error(
                                        "TypeError",
                                        &format!(
                                            "'<' not supported between instances of '{}' and '{}'",
                                            instance.type_name(instance.type_of(right_key)),
                                            instance.type_name(instance.type_of(left_key))
                                        ),
                                    ));
                                }
                                Err(error) => {
                                    // SAFETY: value 归本函数归还。
                                    unsafe { instance.release_object(value.as_ptr()) };
                                    job.release(instance);
                                    return Err(error);
                                }
                            }
                        } else {
                            match instance.truthiness_of(value) {
                                Ok(truthy) => truthy,
                                Err(error) => {
                                    // SAFETY: value 归本函数归还。
                                    unsafe { instance.release_object(value.as_ptr()) };
                                    job.release(instance);
                                    return Err(error);
                                }
                            }
                        };
                        // SAFETY: value 归本函数归还。
                        unsafe { instance.release_object(value.as_ptr()) };
                        decision = Some(truthy);
                        job.pending = None;
                        // 把 job 放回局部继续；state 在 advance 里已消费后由 NeedChild 的 state 放回。
                        // 这里用 job 继续循环。
                        job.pending = None;
                        return drive_sorted_loop(instance, job, decision);
                    }
                }
            }
            Err(error) => {
                if let Some(rest) = job.rest.take() {
                    rest.release(instance);
                }
                return Err(error);
            }
        }
    }
}

pub(crate) fn drive_sorted_loop(
    instance: &Instance,
    job: SortJob,
    decision: Option<bool>,
) -> Result<NonNull<Header>, crate::ExecError> {
    drive_sort(instance, job, decision)
}
