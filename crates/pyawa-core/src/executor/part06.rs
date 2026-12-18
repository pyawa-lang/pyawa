// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub(crate) fn execute_stack<'a>(
    instance: &'a Instance,
    frame: &Owned<'a, Frame>,
) -> Result<ExecOutcome<'a>, ExecError> {
    let mut stack: Vec<FrameSlot<'a>> = Vec::new();
    stack.push(FrameSlot::new(instance, frame.clone())?);
    let mut pending_raise: Option<crate::raise_guard::RaiseRef> = None;
    loop {
        // **异常展开**：把"刚抛出的帧"弹出（守卫恢复到调用者），补一条 traceback，然后交给
        // 调用者自己的异常表；处理不了就把异常记回 `pending_raise` 继续往上一层弹。
        if let Some(exception) = pending_raise.take() {
            let is_base = stack.len() == 1;
            let mut child = stack.pop().expect("栈里至少有一帧");
            if !is_base {
                // 只有**延迟帧**在 `call_callable` 里记过 `enter_call`（底帧由它的调用方记）。
                instance.leave_call();
            }
            // **A-2a**：异常逃出委托帧 ⇒ 生成器作废（置 finished／清 running／还引用）。
            // **A-4 P3c**：先记下委托语义与"是否 CO_ITERABLE_COROUTINE"（`finish_delegate` 会
            // 清掉 delegate 字段）。
            let delegate_mode = child.delegate.as_ref().map(|delegate| delegate.mode);
            let delegate_iterable_coroutine = child.delegate.as_ref().is_some_and(|delegate| {
                // SAFETY: delegate.generator 由本槽持有，存活。
                let object = unsafe { &*delegate.generator.as_ptr().cast::<GeneratorObject>() };
                let frame_header = object.frame();
                // SAFETY: 帧由生成器持有，存活。
                let frame = unsafe { &*frame_header.as_ptr().cast::<Frame>() };
                frame
                    .code()
                    .map(|code| unsafe { code.cast::<CodeObject>().as_ref() }.flags() & 0x100 != 0)
                    .unwrap_or(false)
            });
            child.finish_delegate(instance, true);
            let resume_op = child.resume_op;
            if let Some(overridden) = child.override_result.take() {
                // **A-4 P2**：实例化 `__init__` 失败 ⇒ 预建实例的那份引用归还。
                // SAFETY: 这份由本槽持有。
                unsafe { instance.release_object(overridden.as_ptr()) };
            }
            let next_default = child.next_default.take();
            let native_child = child.native_child;
            drop(child);
            if native_child {
                let parent_slot = stack.last_mut().expect("上面已判非空");
                parent_slot.frame.get().clear_native_plan(instance);
            }
            let mut exception = exception;
            if matches!(delegate_mode, Some(DelegateMode::Next)) && delegate_iterable_coroutine {
                // **A-4 P3c**：与 `resume_generator` 的 CO_ITERABLE_COROUTINE 分支同口径：
                // 体里逃出的 `StopIteration` ⇒ `RuntimeError: generator raised StopIteration`
                // （带 cause／context）。
                // SAFETY: exception 是存活对象。
                let raised = unsafe { exception.get().as_ref() }.ty();
                let stop = instance.hot_type(HotId::StopIteration).expect("StopIteration 已登记");
                if instance.is_subtype(raised, stop) {
                    let message = "generator raised StopIteration";
                    let wrapper = crate::builtin_objects::exception_instance(
                        instance,
                        "RuntimeError",
                        vec![instance.new_str(message)],
                    );
                    // 原异常给 cause／context 各一份（外加错误自己那份 ⇒ 先加两份）。
                    // SAFETY: exception 存活。
                    unsafe {
                        instance.incref_object(exception.get().as_ptr());
                        instance.incref_object(exception.get().as_ptr());
                    }
                    let _ = crate::builtin_objects::ExceptionObject::set_cause_context_suppress(
                        instance,
                        wrapper,
                        Some(exception.get()),
                        Some(exception.get()),
                        true,
                    );
                    exception.discard();
                    exception = crate::raise_guard::RaiseRef::from_owned(instance, wrapper);
                }
            }
            if stack.is_empty() {
                // 底帧没接住 ⇒ 交回 `call_callable`（它会按"调用者上下文"补链并上抛）。
                return Err(ExecError::Raised { exception });
            }
            if let Some(default) = next_default {
                // **A-4 P3**：`next(obj, default)` 的子帧抛异常 ⇒ 只有 `StopIteration` 被吞掉
                // （CALL 结果压 `default`）；其它异常照常派发（默认值归还）。
                let stop = instance
                    .hot_type(HotId::StopIteration)
                    .expect("StopIteration 已登记");
                let raised = unsafe { exception.get().as_ref() }.ty();
                if instance.is_subtype(raised, stop) {
                    exception.discard();
                    let parent_slot = stack.last_mut().expect("上面已判非空");
                    if let Err(error) = parent_slot.frame.get().push(default) {
                        // SAFETY: push 失败 ⇒ 默认值那份归本驱动归还。
                        unsafe { instance.release_object(default.as_ptr()) };
                        return Err(error.into());
                    }
                    continue;
                }
                // SAFETY: 不是 StopIteration ⇒ 默认值归还，异常照常派发。
                unsafe { instance.release_object(default.as_ptr()) };
            }
            if resume_op {
                let parent_slot = stack.last_mut().expect("上面已判非空");
                // **A-4 P3**：`for`／`next` 的耗尽捕获：子帧 `StopIteration` 不派发，存进父帧续点、
                // 回卷到挂起指令重放（handler 会把"已耗尽"翻成 FOR_ITER 的跳转／next 的默认值）。
                if parent_slot.frame.get().captures_stop_iteration() {
                    let stop = instance
                        .hot_type(HotId::StopIteration)
                        .expect("StopIteration 已登记");
                    let raised = unsafe { exception.get().as_ref() }.ty();
                    if instance.is_subtype(raised, stop) {
                        // 捕获：新增一份交给续点，再 `discard` 掉本守卫那份（含 pending 槽）。
                        // SAFETY: exception 存活；这份由本驱动持有。
                        unsafe { instance.incref_object(exception.get().as_ptr()) };
                        parent_slot
                            .frame
                            .get()
                            .store_suspension_exception(instance, exception.get());
                        exception.discard();
                        let ip = parent_slot.frame.get().instruction_pointer();
                        parent_slot.decoder.set_position(ip);
                        continue;
                    }
                }
                // **A-4 P0**：挂起 opcode 的子调用抛异常 ⇒ 父帧续点作废；`memo` 引用归还，
                // 并按 `operand_slots` 弹掉操作数（模拟旧路径"先 pop 再调用"的栈形状，
                // 这样异常表的 `depth` 与改前逐字节同口径）。
                let operands = parent_slot
                    .frame
                    .get()
                    .cancel_suspension_for_raise(instance);
                for _ in 0..operands {
                    let value = parent_slot.frame.get().pop(instance)?;
                    // SAFETY: 弹下来的那份引用归本驱动归还。
                    unsafe { instance.release_object(value.as_ptr()) };
                }
            }
            let parent = stack.last_mut().expect("上一行已判空");
            match dispatch_into_frame(instance, parent, exception) {
                Ok(()) => continue,
                Err(ExecError::Raised { exception }) => {
                    pending_raise = Some(exception);
                    continue;
                }
                Err(other) => return Err(other),
            }
        }

        let event = {
            let slot = stack.last_mut().expect("栈非空");
            run_frame(instance, slot)
        };
        match event {
            Ok(FrameEvent::Return(value)) => {
                if stack.len() == 1 {
                    return Ok(ExecOutcome::Returned(value));
                }
                let mut child = stack.pop().expect("上面已判非底");
                instance.leave_call();
                // **A-2a**：委托帧要收生成器记账（置 finished／清 running／还引用）。
                let delegate_mode = child.delegate.as_ref().map(|delegate| delegate.mode);
                let resume_op = child.resume_op;
                let override_result = child.override_result.take();
                let next_default = child.next_default.take();
                let text_label = child.text_label.take();
                let native_child = child.native_child;
                child.finish_delegate(instance, true);
                // 普通同步返回：内联小整数／None／bool 直接压父栈标签，避免
                // `value_into_raw` 的单例 incref 再 `try_tag`＋release。
                let plain_return = override_result.is_none()
                    && next_default.is_none()
                    && text_label.is_none()
                    && !native_child
                    && !resume_op
                    && delegate_mode.is_none();
                if plain_return {
                    let tag = match &value {
                        Value::None => Some(crate::TaggedValue::none()),
                        Value::Bool(flag) => Some(crate::TaggedValue::bool(*flag)),
                        Value::Int(number) => crate::TaggedValue::try_small_int(*number),
                        Value::Object(_) => None,
                    };
                    if let Some(tag) = tag {
                        drop(child);
                        let parent = stack.last_mut().expect("父帧存在");
                        parent.frame.get().push_tagged(tag)?;
                        continue;
                    }
                }
                // 对象返回值可能借用子帧值栈 ⇒ 物化后再丢子帧。
                let raw = runtime::value_into_raw(instance, value);
                drop(child);
                let parent = stack.last_mut().expect("父帧存在");
                if let Some(overridden) = override_result {
                    // **A-4 P2**：`__init__` 的完成帧。返回值必须是 `None`（参照：
                    // `TypeError: __init__() should return None, not '<类型>'`），CALL 的结果是
                    // 预先建好的实例（`overridden`）。
                    let none = instance.singletons().none();
                    if raw != none {
                        let error = init_return_type_error(instance, raw);
                        // SAFETY: `raw` 是本分支交出的新引用；`overridden` 由本槽持有。
                        unsafe {
                            instance.release_object(raw.as_ptr());
                            instance.release_object(overridden.as_ptr());
                        }
                        match error {
                            ExecError::Raised { exception } => {
                                // 子帧已经弹出 ⇒ 直接把异常派发进父帧自己的异常表
                                // （与 `pending_raise` 同一口径；不能再按"栈顶帧刚抛出"处理）。
                                match dispatch_into_frame(instance, parent, exception) {
                                    Ok(()) => continue,
                                    Err(ExecError::Raised { exception }) => {
                                        pending_raise = Some(exception);
                                        continue;
                                    }
                                    Err(other) => return Err(other),
                                }
                            }
                            other => return Err(other),
                        }
                    }
                    // SAFETY: 子帧返回值 `None` 的那份引用归本驱动归还。
                    unsafe { instance.release_object(raw.as_ptr()) };
                    if let Err(error) = parent.frame.get().push(overridden) {
                        // SAFETY: push 失败 ⇒ 这份仍归本驱动归还。
                        unsafe { instance.release_object(overridden.as_ptr()) };
                        return Err(error.into());
                    }
                    continue;
                }
                // **A-4 P5a-1b**：native 多步续跑统一入口（driver 只处理 Done/Child/Handled/Error）。
                if native_child {
                    let plan = parent
                        .frame
                        .get()
                        .take_native_plan()
                        .expect("native_child 帧必须有续点");
                    match plan.resume(instance, parent, raw) {
                        crate::frame::NativeStep::Done(value) => {
                            if let Err(error) = parent.frame.get().push(value) {
                                // SAFETY: push 失败 ⇒ 这份仍归本驱动归还。
                                unsafe { instance.release_object(value.as_ptr()) };
                                return Err(error.into());
                            }
                        }
                        crate::frame::NativeStep::Child {
                            frame: next_frame,
                            override_result,
                            next_default,
                            text_label,
                        } => {
                            // SAFETY: `call_callable` 用 `mem::forget` 转移了新引用。
                            let child = Owned::new(next_frame.cast::<Frame>(), instance);
                            let mut slot = match FrameSlot::new(instance, child) {
                                Ok(slot) => slot,
                                Err(error) => {
                                    parent.frame.get().clear_native_plan(instance);
                                    if let Some(value) = override_result {
                                        // SAFETY: 这份由本分支持有。
                                        unsafe { instance.release_object(value.as_ptr()) };
                                    }
                                    if let Some(value) = next_default {
                                        // SAFETY: 同上。
                                        unsafe { instance.release_object(value.as_ptr()) };
                                    }
                                    return Err(error);
                                }
                            };
                            slot.override_result = override_result;
                            slot.next_default = next_default;
                            slot.text_label = text_label;
                            slot.native_child = true;
                            stack.push(slot);
                        }
                        crate::frame::NativeStep::Handled => {}
                        crate::frame::NativeStep::Error(ExecError::Raised { exception }) => {
                            pending_raise = Some(exception);
                        }
                        crate::frame::NativeStep::Error(other) => return Err(other),
                    }
                    continue;
                }
                // **A-4 P4**：`repr`／`str` 的文本 dunder 帧：返回值必须是 `str`。
                if let Some(protocol) = text_label {
                    // SAFETY: raw 是本分支交出的新引用。
                    let raw_ty = unsafe { raw.as_ref() }.ty();
                    // 参照：`str` **子类**实例也算合法返回值（`repr()` 原样交回该对象）。
                    if !instance.is_subtype(raw_ty, instance.singletons().str_type()) {
                        // SAFETY: 类型名由注册表持有。
                        let type_name = unsafe { raw_ty.as_ref() }.name();
                        let label = protocol.label();
                        let message = match protocol {
                            crate::frame::TextProtocol::Format => {
                                format!("__format__ must return a str, not {type_name}")
                            }
                            _ => format!("{label} returned non-string (type {type_name})"),
                        };
                        let error = instance.raise_builtin_error("TypeError", &message);
                        // SAFETY: `raw` 归本分支归还。
                        unsafe { instance.release_object(raw.as_ptr()) };
                        match error {
                            ExecError::Raised { exception } => {
                                match dispatch_into_frame(instance, parent, exception) {
                                    Ok(()) => continue,
                                    Err(ExecError::Raised { exception }) => {
                                        pending_raise = Some(exception);
                                        continue;
                                    }
                                    Err(other) => return Err(other),
                                }
                            }
                            other => return Err(other),
                        }
                    }
                    if matches!(protocol, crate::frame::TextProtocol::Ascii) {
                        let text = instance.text_value(raw).unwrap_or_default();
                        let escaped = crate::executor::protocol::escape_non_ascii(&text);
                        // SAFETY: raw 归本分支。
                        unsafe { instance.release_object(raw.as_ptr()) };
                        let escaped = instance.new_str(&escaped);
                        parent.frame.get().push(escaped)?;
                        continue;
                    }
                    // 接管语义：`Frame::push` 接手这份新引用。
                    parent.frame.get().push(raw)?;
                    continue;
                }
                // **A-4 P3c**：生成器委托帧的完成语义（`yield from`／`FOR_ITER`／`next`）。
                if let Some(mode) = delegate_mode {
                    match mode {
                        DelegateMode::Send { return_target } => {
                            if let Some(default) = next_default {
                                // SAFETY: 默认值只在 `next` 模式用；这里归本槽归还。
                                unsafe { instance.release_object(default.as_ptr()) };
                            }
                            // **接管语义**：`Frame::push` 接手 `raw`（新引用）。
                            parent.frame.get().push(raw)?;
                            parent.decoder.set_position(return_target);
                        }
                        DelegateMode::ForIter { jump_target } => {
                            if let Some(default) = next_default {
                                // SAFETY: 同上。
                                unsafe { instance.release_object(default.as_ptr()) };
                            }
                            // 生成器跑完：`for` 只要"耗尽"占位，返回值丢弃。
                            // SAFETY: `raw` 是本分支的新引用。
                            unsafe { instance.release_object(raw.as_ptr()) };
                            push(instance, parent.frame.get(), instance.singletons().null())?;
                            parent.decoder.set_position(jump_target);
                        }
                        DelegateMode::Next => {
                            if let Some(default) = next_default {
                                // `next(gen, default)`：生成器正常收尾 ⇒ 用默认值（`.value` 不用）。
                                // SAFETY: `raw` 是本分支的新引用。
                                unsafe { instance.release_object(raw.as_ptr()) };
                                if let Err(error) = parent.frame.get().push(default) {
                                    // SAFETY: push 失败 ⇒ 默认值那份归本驱动归还。
                                    unsafe { instance.release_object(default.as_ptr()) };
                                    return Err(error.into());
                                }
                            } else {
                                // `next(gen)`：`StopIteration(<返回值>)` 抛在 CALL 位置。
                                let error =
                                    crate::builtin_objects::stop_iteration(instance, Some(raw));
                                match error {
                                    ExecError::Raised { exception } => {
                                        match dispatch_into_frame(instance, parent, exception) {
                                            Ok(()) => continue,
                                            Err(ExecError::Raised { exception }) => {
                                                pending_raise = Some(exception);
                                                continue;
                                            }
                                            Err(other) => return Err(other),
                                        }
                                    }
                                    other => return Err(other),
                                }
                            }
                        }
                    }
                    continue;
                }
                if let Some(default) = next_default {
                    // `next()` 正常返回：默认值不再需要，子帧返回值即 CALL 结果。
                    // SAFETY: 这份由本槽持有。
                    unsafe { instance.release_object(default.as_ptr()) };
                }
                if resume_op {
                    // **A-4 P0**：挂起 opcode 的子调用返回 ⇒ 结果进父帧续点的 `memo`，
                    // decoder 回卷到挂起指令重放（父帧操作数仍在值栈上）。
                    let pushed = parent.frame.get().push_suspension_result(instance, raw);
                    if !pushed {
                        return Err(ExecError::Unsupported {
                            opcode: 0,
                            what: "挂起子调用返回时父帧没有续点（内核记账错）",
                        });
                    }
                    let ip = parent.frame.get().instruction_pointer();
                    parent.decoder.set_position(ip);
                    continue;
                }
                // **接管语义**（与 `CALL` 指令同款）：`raw` 是 `value_into_raw` 交出的**新引用**。
                // 非 plain 路径仍可能物化出小整数单例 ⇒ 折回标签。
                if let Some(tag) = crate::TaggedValue::try_tag_borrowed(instance, raw) {
                    // SAFETY: 标签不持有 raw 那份引用 ⇒ 归还。
                    unsafe { instance.release_object(raw.as_ptr()) };
                    parent.frame.get().push_tagged(tag)?;
                } else {
                    parent.frame.get().push(raw)?;
                }
                continue;
            }
            Ok(FrameEvent::Yield(value)) => {
                if stack.len() == 1 {
                    return Ok(ExecOutcome::Yielded(value));
                }
                // **A-2a**：委托帧让出 ⇒ 值回填父帧值栈，继续父帧（父帧下一条就是
                // `YIELD_VALUE`，会把它逐层让出去）；内层生成器保持挂起。
                let is_delegate = stack
                    .last()
                    .is_some_and(|slot| slot.delegate.is_some());
                if !is_delegate {
                    return Err(ExecError::Unsupported {
                        opcode: 0,
                        what: "显式帧栈里的内层帧让出（生成器函数在 call_callable 里已提前交出对象，不该发生）",
                    });
                }
                // `FrameEvent::Yield` 交的已经是**新引用**（`YIELD_VALUE` 刚从值栈弹出）。
                let raw = value;
                let mut child = stack.pop().expect("已判非底");
                instance.leave_call();
                // 让出只是挂起：清 running、保留生成器（不标 finished）。
                child.finish_delegate(instance, false);
                // **A-4 P3**：`next(obj, default)` 让出 ⇒ 默认值不再需要。
                if let Some(default) = child.next_default.take() {
                    // SAFETY: 这份由本槽持有。
                    unsafe { instance.release_object(default.as_ptr()) };
                }
                if let Some(overridden) = child.override_result.take() {
                    // SAFETY: 这份由本槽持有；完成帧不该让出，走到这里只做归还。
                    unsafe { instance.release_object(overridden.as_ptr()) };
                }
                drop(child);
                let parent = stack.last_mut().expect("父帧存在");
                // 接管语义：raw 是新引用，父帧下一条 `YIELD_VALUE` 会把它弹出去。
                parent.frame.get().push(raw)?;
                continue;
            }
            Err(ExecError::DeferredScriptCall {
                frame: child_frame,
                result_override,
                next_default,
                text_label,
                native_child,
            }) => {
                // SAFETY: `call_callable` 用 `mem::forget` **转移**了这份引用（新引用契约）。
                // SAFETY: `child_frame` 是 `call_callable` 用 `mem::forget` 转移过来的**新引用**。
                let child: Owned<'a, Frame> = Owned::new(child_frame.cast::<Frame>(), instance);
                let mut slot = match FrameSlot::new(instance, child) {
                    Ok(slot) => slot,
                    Err(error) => {
                        if let Some(value) = result_override {
                            // SAFETY: 这份由本变体持有，建槽失败要归还。
                            unsafe { instance.release_object(value.as_ptr()) };
                        }
                        if let Some(value) = next_default {
                            // SAFETY: 同上。
                            unsafe { instance.release_object(value.as_ptr()) };
                        }
                        return Err(error);
                    }
                };
                slot.override_result = result_override;
                slot.next_default = next_default;
                slot.text_label = text_label;
                slot.native_child = native_child;
                if let Some(function) = instance.take_pending_function() {
                    let previous = instance.current_function();
                    instance.set_current_function(Some(function));
                    slot.function_guard = Some(CurrentFunctionGuard { instance, previous });
                }
                stack.push(slot);
                continue;
            }
            Err(ExecError::DeferredGeneratorIter {
                generator,
                sent,
                jump_target,
            }) => {
                // **A-4 P3c**：`FOR_ITER` 命中生成器 ⇒ 把生成器帧作为委托帧压栈
                // （不再 `resume_generator → execute`）。`running` 已由 handler 置位；
                // `finish_delegate` 出栈时清 `running`／按需标 `finished`。
                let frame_header =
                    unsafe { (&*generator.as_ptr().cast::<GeneratorObject>()).frame() };
                // SAFETY: 帧由生成器持有，这里新增一份引用交给守卫。
                unsafe { instance.incref_object(frame_header.as_ptr()) };
                let child: Owned<'a, Frame> = Owned::new(frame_header.cast::<Frame>(), instance);
                let slot = match FrameSlot::new_delegate(
                    instance,
                    child,
                    generator,
                    sent,
                    DelegateMode::ForIter { jump_target },
                ) {
                    Ok(slot) => slot,
                    Err(error) => {
                        // `enter_call`／`running` 已由 handler 记账 ⇒ 建槽失败要还回去。
                        instance.leave_call();
                        let object =
                            unsafe { &*generator.as_ptr().cast::<GeneratorObject>() };
                        object.set_running(false);
                        // SAFETY: `new_delegate` 失败已归还 generator／sent。
                        unsafe { instance.release_object(generator.as_ptr()) };
                        return Err(error);
                    }
                };
                // **P3c**：首次恢复即"已启动"。
                // SAFETY: generator 由本槽持有，存活。
                unsafe { &*generator.as_ptr().cast::<GeneratorObject>() }.mark_started();
                stack.push(slot);
                continue;
            }
            Err(ExecError::DeferredGeneratorNext {
                generator,
                sent,
                default,
            }) => {
                let frame_header =
                    unsafe { (&*generator.as_ptr().cast::<GeneratorObject>()).frame() };
                // SAFETY: 帧由生成器持有，这里新增一份引用交给守卫。
                unsafe { instance.incref_object(frame_header.as_ptr()) };
                let child: Owned<'a, Frame> = Owned::new(frame_header.cast::<Frame>(), instance);
                let mut slot = match FrameSlot::new_delegate(
                    instance,
                    child,
                    generator,
                    sent,
                    DelegateMode::Next,
                ) {
                    Ok(slot) => slot,
                    Err(error) => {
                        instance.leave_call();
                        let object =
                            unsafe { &*generator.as_ptr().cast::<GeneratorObject>() };
                        object.set_running(false);
                        // SAFETY: `new_delegate` 失败已归还 generator／sent；default 仍归本臂。
                        if let Some(value) = default {
                            unsafe { instance.release_object(value.as_ptr()) };
                        }
                        unsafe { instance.release_object(generator.as_ptr()) };
                        return Err(error);
                    }
                };
                // **P3c**：首次恢复即"已启动"（`send` 的 just-started 判定依赖它）。
                // SAFETY: generator 由本槽持有，存活。
                unsafe { &*generator.as_ptr().cast::<GeneratorObject>() }.mark_started();
                slot.next_default = default;
                stack.push(slot);
                continue;
            }
            Err(ExecError::SuspendScriptCall { frame: child_frame }) => {
                // **A-4 P0**：父帧 opcode 挂起 ⇒ 压子帧；返回时结果进父帧续点并回卷重放。
                // SAFETY: `child_frame` 是 `call_callable` 用 `mem::forget` 转移过来的**新引用**。
                let child: Owned<'a, Frame> = Owned::new(child_frame.cast::<Frame>(), instance);
                let mut slot = FrameSlot::new(instance, child)?;
                slot.resume_op = true;
                stack.push(slot);
                continue;
            }
            Err(ExecError::DeferredGeneratorSend {
                generator,
                sent,
                return_target,
            }) => {
                // **A-2a**：`SEND` 命中生成器 ⇒ 压**委托帧**（帧已在堆上；不新开原生 `execute`）。
                // SAFETY: generator 是活着的生成器（`SEND` 里刚做的 `running` 校验）；其帧由它持有。
                let frame_header =
                    unsafe { (&*generator.as_ptr().cast::<GeneratorObject>()).frame() };
                // SAFETY: 帧由生成器持有，这里新增一份引用交给守卫。
                unsafe { instance.incref_object(frame_header.as_ptr()) };
                let child: Owned<'a, Frame> = Owned::new(frame_header.cast::<Frame>(), instance);
                let slot = match FrameSlot::new_delegate(
                    instance,
                    child,
                    generator,
                    sent,
                    DelegateMode::Send { return_target },
                ) {
                    Ok(slot) => slot,
                    Err(error) => {
                        // `SEND` 已经为本帧记过 `enter_call` ⇒ 建槽失败要还回去
                        //（`new_delegate` 自己负责归还 generator／sent 两张新引用）。
                        instance.leave_call();
                        return Err(error);
                    }
                };
                stack.push(slot);
                continue;
            }
            Err(ExecError::Raised { exception }) => {
                pending_raise = Some(exception);
                continue;
            }
            Err(other) => {
                // 机器级错误：不再逐帧派发；按 LIFO 收掉延迟帧的 `enter_call` 记账后原样上抛。
                while stack.len() > 1 {
                    let mut child = stack.pop().expect("非空");
                    instance.leave_call();
                    child.finish_delegate(instance, true);
                    let resume_op = child.resume_op;
                    if let Some(overridden) = child.override_result.take() {
                        // SAFETY: 机器错误终止 ⇒ 预建实例那份引用归还。
                        unsafe { instance.release_object(overridden.as_ptr()) };
                    }
                    drop(child);
                    if resume_op {
                        // **A-4 P0**：机器错误终止时父帧续点也要释放 `memo` 引用。
                        if let Some(parent) = stack.last() {
                            parent.frame.get().finish_suspension(instance);
                        }
                    }
                }
                return Err(other);
            }
        }
    }
}


