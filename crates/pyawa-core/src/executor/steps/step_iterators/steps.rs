// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub(super) fn step_get_iter<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, opcode_number: u8) -> Result<Step<'a>, ExecError> {
                    // 实测：GET_ITER 净 0（弹被迭代对象、压迭代器）；语义全在 `iter_value` 里
                    // （`itertools.islice` 一类走同一处实现 ⇒ 消息与行为不会分叉）
                    // **A-4 P3**：用户脚本 `__iter__` ⇒ 走挂起内核（操作数留在值栈上、memo 重放）。
                    if let Ok(iterable) = frame.get().peek(instance) {
                        if user_iter_is_script(instance, iterable) {
                            let ip = frame.get().instruction_pointer();
                            if !frame.get().suspension_matches(opcode_number, ip) {
                                frame.get().begin_suspension(opcode_number, ip, 1);
                            }
                            frame.get().rewind_suspension_cursor();
                            frame.get().arm_suspension(true);
                            let outcome = iter_value(instance, iterable);
                            frame.get().arm_suspension(false);
                            match outcome {
                                Ok(iterator) => {
                                    frame.get().finish_suspension(instance);
                                    let iterable = frame.get().pop(instance)?;
                                    if iterator != iterable {
                                        release(instance, iterable);
                                    }
                                    push(instance, frame.get(), iterator)?;
                                    release(instance, iterator);
                                    if iterator == iterable {
                                        // `iter(迭代器) is 它自己`：`iter_value` 新增的那份由上面的
                                        // release 归还；**pop 出来的旧引用**也要还（否则每次
                                        // GET_ITER 泄漏迭代器及其 target）。
                                        release(instance, iterable);
                                    }
                                }
                                Err(ExecError::SuspendScriptCall { frame: child }) => {
                                    return Err(ExecError::SuspendScriptCall { frame: child });
                                }
                                Err(error) => {
                                    frame.get().finish_suspension(instance);
                                    return Err(error);
                                }
                            }
                            return Ok(Step::Continue);
                        }
                    }
                    let iterable = frame.get().pop(instance)?;
                    match iter_value(instance, iterable) {
                        Ok(iterator) => {
                            // 迭代器可能**就是**入参（`iter(迭代器) is 它自己`）⇒ 别释放
                            if iterator != iterable {
                                release(instance, iterable);
                            }
                            push(instance, frame.get(), iterator)?;
                            release(instance, iterator);
                            if iterator == iterable {
                                // 同上：identity 迭代器的旧 pop 引用必须归还。
                                release(instance, iterable);
                            }
                        }
                        Err(error) => {
                            release(instance, iterable);
                            return Err(error);
                        }
                    }
    Ok(Step::Continue)
}

pub(super) fn step_send<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, decoder: &mut Decoder, instruction: &Instruction, opcode_number: u8) -> Result<Step<'a>, ExecError> {
    let _ = instruction;
                    // 实测：`SEND delta` 净 0 —— 栈是 `[接收者, 送进去的值]`，
                    // 让出就压"让出的值"并**往下走**（下一条通常是 `YIELD_VALUE` 把它再让出去），
                    // 跑完就压"接收者的返回值"并**跳转 delta**（跳到 `END_SEND`）。
                    let sent = frame.get().pop(instance)?;
                    let receiver = frame.get().peek(instance)?;
                    let target = instruction.jump_target().ok_or(ExecError::Unsupported {
                        opcode: opcode_number,
                        what: "BC-55：SEND 没有跳转目标",
                    })?;
                    // **S1.1（`AB-88`/`AB-90`）**：宿主 awaitable 的 SEND 两阶段；
                    // 状态按**当前帧**索引 ⇒ 同一宿主对象被多个协程 await 也不串态。
                    if let Some(current) = instance.current_frame() {
                        if let Some((object_key, token, yielded)) = instance.host_await_state(current) {
                            if object_key != receiver.as_ptr() as usize {
                                return Err(raise_builtin(
                                    instance,
                                    "RuntimeError",
                                    "宿主 await 状态与接收者不一致（S1.1）",
                                ));
                            }
                            if !yielded {
                                instance.mark_host_await_yielded(current);
                                release(instance, sent);
                                // token 是 u64：用十进制整数对象承载，避免 `as i64` 截断。
                                let token_text = token.to_string();
                                let token_value = instance
                                    .new_int_from_decimal(&token_text)
                                    .expect("u64 token 的十进制串一定可解析");
                                frame.get().push(token_value)?;
                                return Ok(Step::Continue);
                            }
                            instance.finish_host_await(current);
                            frame.get().push(sent)?;
                            decoder.set_position(target);
                            return Ok(Step::Continue);
                        }
                    }
                    // SAFETY: receiver 在帧值栈上，存活。
                    let receiver_type = unsafe { receiver.as_ref() }.ty();
                    // 生成器与协程走**同一条**恢复路径（载荷同形）；协程的 `throw`／`close` 也一样
                    let is_generator = receiver_type == instance.hot_type(HotId::Generator).expect("generator 已登记");
                    let is_coroutine = receiver_type == instance.hot_type(HotId::Coroutine).expect("coroutine 已登记");
                    let is_async_generator = receiver_type == instance.hot_type(HotId::AsyncGenerator).expect("async_generator 已登记");
                    let is_asend = receiver_type == instance.hot_type(HotId::Asend).expect("async_generator_asend 已登记");
                    if is_asend {
                        // `await agen.__anext__()`：推进**底层**异步生成器一次。
                        // 送进去的值以包装对象里记着的为准（`__anext__()` 是 `None`）。
                        // SAFETY: 类型身份已确认。
                        let asend = unsafe { &*receiver.as_ptr().cast::<AsendObject>() };
                        let inner = asend.generator();
                        let carried = asend.sent();
                        let mode = asend.mode.get();
                        release(instance, sent);
                        // **`aclose()`**（round 233）：把 `GeneratorExit` 抛进底层并**推进到底**，
                        // 吞掉 `GeneratorExit`／`StopAsyncIteration`，`await` 结果是 `None` ✓。
                        if mode == 1 {
                            let generator_exit_type = instance.hot_type(HotId::GeneratorExit)
                                .expect("GeneratorExit 在引导期已登记");
                            let exception = crate::executor::format::new_exception(
                                instance,
                                generator_exit_type,
                                "",
                            );
                            let mut outcome = resume_generator_with_raise(instance, inner, exception);
                            loop {
                                match outcome {
                                    Ok(GeneratorOutcome::Yielded(value)) => {
                                        release(instance, value);
                                        let exception = crate::executor::format::new_exception(
                                            instance,
                                            generator_exit_type,
                                            "",
                                        );
                                        outcome =
                                            resume_generator_with_raise(instance, inner, exception);
                                    }
                                    Ok(GeneratorOutcome::Returned(value)) => {
                                        release(instance, value);
                                        break;
                                    }
                                    Err(ExecError::Raised { exception }) => {
                                        // SAFETY: exception 是存活对象。
                                        let ty = unsafe { exception.get().as_ref() }.ty();
                                        let is_swallowed = instance.hot_type(HotId::GeneratorExit)
                                            .is_some_and(|base| instance.is_subtype(ty, base))
                                            || instance.hot_type(HotId::StopAsyncIteration)
                                                .is_some_and(|base| instance.is_subtype(ty, base));
                                        if is_swallowed {
                                            exception.discard();
                                            break;
                                        }
                                        return Err(ExecError::Raised { exception });
                                    }
                                    Err(other) => return Err(other),
                                }
                            }
                            push(instance, frame.get(), instance.singletons().none())?;
                            decoder.set_position(target);
                            return Ok(Step::Continue);
                        }
                        // **`athrow(exc)`**（round 233）：把 `carried` 里的异常抛进底层 ✓；
                        // 让出的值照 `asend` 的"一步完成"口径交出去 ✓。
                        if mode == 2 {
                            let exception = carried.ok_or(()).map_err(|_| {
                                instance.raise_builtin_error("TypeError", "athrow 缺少异常对象")
                            })?;
                            match resume_generator_with_raise(instance, inner, exception)? {
                                GeneratorOutcome::Yielded(value) => {
                                    frame.get().push(value)?;
                                    decoder.set_position(target);
                                }
                                GeneratorOutcome::Returned(value) => {
                                    frame.get().push(value)?;
                                    decoder.set_position(target);
                                }
                            }
                            return Ok(Step::Continue);
                        }
                        // **中间 await 的让出要"内循环"消化**（round 244）：异步生成器体里的
                        // `await` 也走 `YIELD_VALUE`（`SEND; YIELD_VALUE 1; RESUME 3; …` ✓）——
                        // 那些让出**不是**生成器的值 ✗，要原样再驱动下去；只有**生成器语句的 `yield`**
                        // 才是"`await asend` 完成"的那一刻 ✓（`test_asyncgen` 的
                        // `test_async_gen_iteration_01`：`await awaitable()` 让出的 `('result',)`
                        // 先前被当成值交出去 ⇒ 列表里混进 `('result',)` ✗）。
                        // 异步生成器内部若正挂起在**宿主 await** 上：内层让出的 token
                        // 必须交给外层宿主 loop（不能当普通中间 await 吞掉）；外层下一次
                        // SEND 送进来的值要传给内层，而不是被 asend 忽略。
                        let inner_frame = unsafe {
                            (&*inner.as_ptr().cast::<GeneratorObject>()).frame()
                        };
                        let inner_host_wait = instance.host_await_state(inner_frame).is_some();
                        let mut carried_value = if inner_host_wait {
                            Some(sent)
                        } else {
                            release(instance, sent);
                            carried
                        };
                        loop {
                            match resume_generator(instance, inner, carried_value)? {
                                GeneratorOutcome::Yielded(value) => {
                                    let inner_frame_now = unsafe {
                                        (&*inner.as_ptr().cast::<GeneratorObject>()).frame()
                                    };
                                    if instance.host_await_state(inner_frame_now).is_some() {
                                        // 宿主 await 的 token：作为真正让出冒泡给最外层驱动者
                                        // （不能跳到 END_SEND 把它当成 asend 的结果）。
                                        frame.get().push(value)?;
                                        break;
                                    }
                                    if generator_suspended_inside_await(inner) {
                                        // 中间让出：丢掉让出值（外层的驱动者会看到 `None` 以外的
                                        // 值后再送 `None` —— 本层的 `async for`／`run_until_complete`
                                        // 都送 `None` ✓，如实按 `None` 继续 ✓）。
                                        release(instance, value);
                                        carried_value = Some(instance.singletons().none());
                                        continue;
                                    }
                                    // **一步完成**：`await asend` 的语义就是"推进一次并把值交出来"
                                    // （实测 `asend.send(None)` ⇒ `StopIteration(值)`），所以这里走
                                    // "耗尽"那一支——压值并跳到 `END_SEND`，**不**让出去。
                                    frame.get().push(value)?;
                                    decoder.set_position(target);
                                    break;
                                }
                                GeneratorOutcome::Returned(value) => {
                                    frame.get().push(value)?;
                                    decoder.set_position(target);
                                    break;
                                }
                            }
                        }
                        return Ok(Step::Continue);
                    }
                    if !is_generator && !is_coroutine && !is_async_generator {
                        // 普通迭代器：参照实现的语义是"取下一个"（`yield from [1, 2]` 就走这条）。
                        let sent_is_none =
                            unsafe { sent.as_ref() }.ty() == instance.singletons().none_type();
                        if sent_is_none {
                            release(instance, sent);
                            match advance_iterator(instance, receiver, opcode_number)? {
                                Some(item) => frame.get().push(item)?,
                                None => {
                                    // 耗尽：压"迭代器的返回值"——普通迭代器没有返回值，压 `None`
                                    // （`yield from` 的 `END_SEND` 会把接收者收掉、留下这一格）
                                    push(instance, frame.get(), instance.singletons().none())?;
                                    decoder.set_position(target);
                                }
                            }
                            return Ok(Step::Continue);
                        }
                        // **A-2a（PEP 380 的"子迭代器 send"）**：送非 None 时参照走
                        // `receiver.send(sent)`（没有 `send` 属性 ⇒ `AttributeError`）；返回的值
                        // 就是本次让出值，`StopIteration` 的 `value` 就是 `SEND` 的返回值。
                        // 先前这里一律报 `Unsupported` ✗ —— canonical 循环修好后送非 None 的值
                        // 会真的流到这里（`yield from [1, 2]` 后 `send(5)` ⇒ 参照 `AttributeError`）。
                        let method = match attribute_optional(instance, receiver, "send") {
                            Ok(Some(method)) => method,
                            Ok(None) => {
                                let receiver_type = unsafe { receiver.as_ref() }.ty();
                                let name = instance.type_name(receiver_type);
                                release(instance, sent);
                                return Err(raise_builtin(
                                    instance,
                                    "AttributeError",
                                    &format!("'{name}' object has no attribute 'send'"),
                                ));
                            }
                            Err(error) => {
                                release(instance, sent);
                                return Err(error);
                            }
                        };
                        let outcome = call_value(instance, method, &[sent], &[]);
                        release(instance, method);
                        release(instance, sent);
                        match outcome {
                            Ok(value) => {
                                // 子迭代器 send 返回的让出值 ⇒ push 后继续（下一条 `YIELD_VALUE`）。
                                frame.get().push(value)?;
                            }
                            Err(ExecError::Raised { exception }) => {
                                // SAFETY: exception 是存活对象。
                                let raised = unsafe { exception.get().as_ref() }.ty();
                                let stop_iteration = instance
                                    .hot_type(HotId::StopIteration)
                                    .expect("StopIteration 已登记");
                                if instance.is_subtype(raised, stop_iteration) {
                                    // `StopIteration(value)` ⇒ 压 value（没有实参 ⇒ `None`），跳 END_SEND。
                                    // SAFETY: 类型已确认 ⇒ 载荷是 `ExceptionObject`。
                                    let exception_object = unsafe {
                                        &*exception.get().as_ptr().cast::<ExceptionObject>()
                                    };
                                    let value = match exception_object.args().first().copied() {
                                        Some(value) => {
                                            // SAFETY: 值由异常对象持有；这里新增一份交给帧。
                                            unsafe { instance.incref_object(value.as_ptr()) };
                                            value
                                        }
                                        None => instance.singletons().none(),
                                    };
                                    exception.discard();
                                    frame.get().push(value)?;
                                    decoder.set_position(target);
                                } else {
                                    return Err(ExecError::Raised { exception });
                                }
                            }
                            Err(other) => return Err(other),
                        }
                        return Ok(Step::Continue);
                    }
                    // SAFETY: 类型身份已确认。
                    let generator = unsafe { &*receiver.as_ptr().cast::<GeneratorObject>() };
                    if generator.finished() {
                        // 已经跑完：送进去的值没用上，直接走"耗尽"那一路
                        release(instance, sent);
                        push(instance, frame.get(), instance.singletons().none())?;
                        decoder.set_position(target);
                        return Ok(Step::Continue);
                    }
                    // **A-2a**：`yield from` 的委托链改**显式推进**（内联进 `execute_stack` 的
                    // 委托帧），不再 `resume_generator → execute` 递归（深链会吃 D1 原生预算）。
                    // 只有**精确 generator** 走这条；`coroutine`／`async_generator`／`asend` 的
                    // SEND 分支原样保留（await／async for 的递归不受影响）。
                    if is_generator {
                        // 重入守卫（与 `resume_generator` 同一文案：`ValueError: … already executing`）。
                        if generator.running() {
                            release(instance, sent);
                            let word = instance.type_name(unsafe { receiver.as_ref() }.ty());
                            return Err(raise_builtin(
                                instance,
                                "ValueError",
                                &format!("{word} already executing"),
                            ));
                        }
                        // 委托帧计入**语义**递归额度（`recursion_limit`；与 CPython `SEND_GEN` 里
                        // `py_recursion_remaining--` 同口径）。**不碰** D1／`MAX_NATIVE_DEPTH`。
                        if instance.enter_call().is_err() {
                            release(instance, sent);
                            return Err(instance.raise_builtin_error(
                                "RecursionError",
                                "maximum recursion depth exceeded",
                            ));
                        }
                        // `running` 在委托帧出栈时由 `FrameSlot::finish_delegate` 清掉；
                        // 生成器引用新增一份交给委托帧（出栈时归还）。
                        generator.set_running(true);
                        // **A-2b**：记下本次 `yield from` 的 `SEND` 前向目标（父帧若挂起于
                        // yield from，throw／close 链路由在"内层返回"时要用它跳到 `END_SEND`）。
                        frame.get().set_yield_from_return_target(target);
                        // SAFETY: receiver 在父帧值栈上，存活；新增一份交给委托帧。
                        unsafe { instance.incref_object(receiver.as_ptr()) };
                        return Err(ExecError::DeferredGeneratorSend {
                            generator: receiver,
                            sent,
                            return_target: target,
                        });
                    }
                    // 协程／异步生成器：沿用原"恢复生成器"的同一段逻辑（`send`／`__next__` 同一条）。
                    match resume_generator(instance, receiver, Some(sent))? {
                        GeneratorOutcome::Yielded(value) => {
                            // 让出的值是**新引用**，裸 `Frame::push` 正好接手
                            frame.get().push(value)?;
                        }
                        GeneratorOutcome::Returned(value) => {
                            frame.get().push(value)?;
                            decoder.set_position(target);
                        }
                    }
    Ok(Step::Continue)
}

