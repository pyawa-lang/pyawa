// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `BC-56` 与调用（`CALL`／`CALL_KW`）。

/// **异常派发**（`BC-60` ①）：按异常表找到处理块，回退值栈到 `depth`、按 `lasti` 压偏移、
/// 压异常实例、跳到入口；没有处理块就把它继续往外抛。
///
/// 两条路径共用它：指令自己报错（`Err(Raised)`）与**恢复时要先抛**（生成器的 `throw`／`close`）。
pub(crate) fn dispatch_raise(
    instance: &Instance,
    frame: &Frame,
    exceptiontable: &[u8],
    offset_bytes: usize,
    exception: crate::raise_guard::RaiseRef,
    decoder: &mut Decoder,
) -> Result<(), ExecError> {
    let table = parse_exception_table(exceptiontable).map_err(ExecError::Decode)?;
    let handler = table
        .iter()
        .find(|entry| entry.start <= offset_bytes && offset_bytes < entry.end);
    let Some(entry) = handler else {
        // 没有处理块 ⇒ 把守卫**原样 move** 给调用方（继续往外抛）。
        return Err(ExecError::Raised { exception });
    };
    if crate::diag::flag_site!("PYAWA_TRY_DEPTH_DEBUG") {
        eprintln!("[try_depth] 展开 实际栈深={} 记账 depth={}", frame.depth(), entry.depth);
    }
    while frame.depth() > entry.depth {
        release(instance, frame.pop(instance)?);
    }
    // **先把值栈弹到异常表记的深度** ✓（第 164 轮的真 bug ✗）：先前漏了这一步 ⇒ 处理块带着多余的
    //   栈项开跑 ✓ ⇒ 症状有两种：「弹出个 `int`」（陈旧的栈项被当成异常 ✓）与 `StackUnderflow` ✗。
    for value in frame.truncate_stack(instance, entry.depth as usize) {
        release(instance, value);
    }
    if entry.lasti {
        push_int(instance, frame, (offset_bytes / 2) as i64)?;
    }
    // `push` 是**借用**接口（内部 `own` 新增一份）⇒ 守卫自己的那份要归还。
    // **RAII**：`discard`（幂等）＝ 旧"`record_consumed` ＋ `release`"；这就是"被处理块接住"
    // 的标准消费点，随后的 Drop 不再重复。
    push(instance, frame, exception.get())?;
    // 只还 `Err` 那份，**保留 `pending` 槽**（旧 `dispatch_raise` 口径：槽是实例可见状态）。
    exception.release_keeping_pending();
    decoder.set_position(entry.target / 2);
    Ok(())
}

/// **恢复一个生成器**：把 `sent` 送进挂起的帧，跑到下一次让出或跑完。
///
/// `SEND` 与生成器方法 `send`／`__next__` 共用这一段——栈效应与"跑完"的记账只有一处真相。
/// 返回的两个值都是**新引用**（调用方接手）。
pub(crate) enum GeneratorOutcome {
    /// 又让出了一次（值是**新引用**）。
    Yielded(NonNull<Header>),
    /// 跑完了（返回值是**新引用**；生成器已置"跑完"）。
    Returned(NonNull<Header>),
}

pub(crate) fn resume_generator(
    instance: &Instance,
    generator: NonNull<Header>,
    sent: Option<NonNull<Header>>,
) -> Result<GeneratorOutcome, ExecError> {
    // SAFETY: 调用方保证 generator 是本实例里存活的生成器。
    let object = unsafe { &*generator.as_ptr().cast::<GeneratorObject>() };
    // **重入守卫** ✓（round 56）：生成器体里再驱动自己 ⇒ 参照 `ValueError: <种类> already executing`；
    // 先前不查 ✗ ⇒ 递归恢复同一帧 ⇒ `帧操作失败：StackUnderflow`（`test_genexps` ✓）。
    if object.running() {
        let word = instance.type_name(unsafe { generator.as_ref() }.ty());
        return Err(crate::executor::runtime::raise_builtin(
            instance,
            "ValueError",
            &format!("{word} already executing"),
        ));
    }
    object.set_running(true);
    let outcome = (|| -> Result<GeneratorOutcome, ExecError> {
    let frame_header = object.frame();
    let generator_frame = Owned::new(
        // SAFETY: frame_header 由生成器持有，这里新增一份引用交给守卫。
        {
            unsafe { instance.incref_object(frame_header.as_ptr()) };
            frame_header.cast::<Frame>()
        },
        instance,
    );
    if generator_frame.get().is_suspended() {
        generator_frame.get().resume()?;
    }
    // "送进去的值"要落在恢复后的值栈顶（`yield` 表达式的值）；`push` 会新增一份引用，
    // 所以送出的那份随后要还（调用方给的是借用的视图或已有引用）。
    match sent {
        Some(value) => {
            push(instance, generator_frame.get(), value)?;
        }
        None => {
            let none = instance.singletons().none();
            push(instance, generator_frame.get(), none)?;
        }
    }
    match execute(instance, &generator_frame) {
        Ok(ExecOutcome::Yielded(value)) => Ok(GeneratorOutcome::Yielded(value)),
        Ok(ExecOutcome::Returned(value)) => {
            object.mark_finished();
            let raw = value_into_raw(instance, value);
            // **异步生成器**跑完不是"返回值"，而是 `StopAsyncIteration`（`async for` 靠它收尾）
            if instance.type_name(unsafe { generator.as_ref() }.ty()) == "async_generator" {
                release(instance, raw);
                return Err(async_generator_exhausted(instance));
            }
            Ok(GeneratorOutcome::Returned(raw))
        }
        Err(error) => {
            // 让出点之后出错 ⇒ 生成器就此作废（参照实现同：之后再取就是耗尽）
            object.mark_finished();
            // **协程**里逃出来的 `StopIteration` 要变成 `RuntimeError`。实测两句话都在，
            // 词由**被驱动的对象种类**决定：协程 ⇒ `coroutine raised StopIteration`，
            // `CO_ITERABLE_COROUTINE`（0x100）生成器 ⇒ `generator raised StopIteration`。
            // 转换放在这里而不是只靠 `INTRINSIC_STOPITERATION_ERROR`，是因为**这里知道种类**
            // （那条 intrinsic 在栈上只看到异常对象）。普通生成器的 `yield from` 不走这条：
            // 那里 `StopIteration` 是**返回值**机制。
            if let ExecError::Raised { exception } = &error {
                // SAFETY: exception 是存活对象。
                let ty = unsafe { exception.get().as_ref() }.ty();
                let stop_iteration = instance.hot_type(HotId::StopIteration).expect("StopIteration 已登记");
                // SAFETY: generator 是本实例里存活的对象。
                let is_coroutine =
                    unsafe { generator.as_ref() }.ty() == instance.hot_type(HotId::Coroutine).expect("coroutine 已登记");
                let code_flags = {
                    let frame_header = object.frame();
                    // SAFETY: 帧由生成器持有，存活。
                    let generator_frame = unsafe { &*frame_header.as_ptr().cast::<Frame>() };
                    match generator_frame.code() {
                        // SAFETY: code 由帧持有，存活。
                        Some(code) => unsafe { code.cast::<CodeObject>().as_ref() }.flags(),
                        None => 0,
                    }
                };
                let iterable_coroutine = code_flags & 0x100 != 0;
                // **异步生成器**（round 245）：体里逃出来的 `StopIteration`／`StopAsyncIteration`
                // 都要变成 `RuntimeError`（参照原话 `async generator raised …` ✓；
                // `Lib/test/test_asyncgen.py` 的 exception_05／06 ✓）。
                // SAFETY: generator 存活。
                let is_async_generator =
                    unsafe { generator.as_ref() }.ty() == instance.hot_type(HotId::AsyncGenerator).expect("async_generator 已登记");
                if is_async_generator {
                    let stop_async_iteration = instance.hot_type(HotId::StopAsyncIteration).expect("StopAsyncIteration 已登记");
                    let word = if instance.is_subtype(ty, stop_iteration) {
                        Some("StopIteration")
                    } else if instance.is_subtype(ty, stop_async_iteration) {
                        Some("StopAsyncIteration")
                    } else {
                        None
                    };
                    if let Some(word) = word {
                        let message = format!("async generator raised {word}");
                        let wrapper = crate::builtin_objects::exception_instance(
                            instance,
                            "RuntimeError",
                            vec![instance.new_str(&message)],
                        );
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
                        // **RAII**：原异常那份由 `error` 守卫在返回时 Drop 归还（cause/context 各持
                        // 一份 ⇒ 手工 incref 两次后不再显式 release）。
                        return Err(ExecError::Raised {
                            exception: crate::raise_guard::RaiseRef::from_owned(instance, wrapper),
                        });
                    }
                }
                if instance.is_subtype(ty, stop_iteration) && (is_coroutine || iterable_coroutine) {
                    let word = if is_coroutine { "coroutine" } else { "generator" };
                    let message = format!("{word} raised StopIteration");
                    // **PEP 479**：包装出的 `RuntimeError` 要带走 cause／context（round 64 ✓）。
                    let wrapper = crate::builtin_objects::exception_instance(
                        instance,
                        "RuntimeError",
                        vec![instance.new_str(&message)],
                    );
                    // 原异常要给**两份**引用（cause 与 context 各一份 ✓）+ 错误自己那份
                    // = **3 份** ⇒ 先各加一份（两次 ✓），下面再还错误自己那份 ✓。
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
                    // **RAII**：原异常那份由 `error` 守卫在返回时 Drop 归还（cause/context 各持
                    // 一份 ⇒ 手工 incref 两次后不再显式 release）。
                    return Err(ExecError::Raised {
                        exception: crate::raise_guard::RaiseRef::from_owned(instance, wrapper),
                    });
                }
            }
            Err(error)
        }
    }
    })();
    object.set_running(false);
    outcome
}

/// 异步生成器耗尽时抛的东西（`async for` 的结束信号）。
pub(crate) fn async_generator_exhausted(instance: &Instance) -> ExecError {
    let exception = crate::builtin_objects::exception_instance(
        instance,
        "StopAsyncIteration",
        Vec::new(),
    );
    raise(instance, exception)
}

/// **恢复生成器并立刻抛一个异常**（`throw`／`close`）：异常放进帧的"待抛"格，
/// 由 `execute` 按**本帧的**异常表派发（生成器体里的 `try/except` 因此能接住）。
pub(crate) fn resume_generator_with_raise(
    instance: &Instance,
    generator: NonNull<Header>,
    exception: NonNull<Header>,
) -> Result<GeneratorOutcome, ExecError> {
    // SAFETY: 调用方保证 generator 是本实例里存活的生成器。
    let object = unsafe { &*generator.as_ptr().cast::<GeneratorObject>() };
    // **A-2b**：与 [`resume_generator`] 对称地记账 `running` —— throw／close 也是在**执行**
    // 生成器体（先前不置位 ⇒ 执行期间对自身的 throw／close 检测不到、A-2a 的委托帧也会把它
    // 当"未在执行"）。
    object.set_running(true);
    let outcome = (|| -> Result<GeneratorOutcome, ExecError> {
        let frame_header = object.frame();
        let generator_frame = Owned::new(
            // SAFETY: frame_header 由生成器持有，这里新增一份引用交给守卫。
            {
                unsafe { instance.incref_object(frame_header.as_ptr()) };
                frame_header.cast::<Frame>()
            },
            instance,
        );
        if generator_frame.get().is_suspended() {
            generator_frame.get().resume()?;
        }
        // 帧接手的是**新引用**（`Frame::clear` 会释放它）
        // SAFETY: exception 由调用方保证存活。
        unsafe { instance.incref_object(exception.as_ptr()) };
        if let Some(previous) = generator_frame.get().set_pending_raise(Some(exception)) {
            // SAFETY: 被顶下来的那份由帧交出。
            unsafe { instance.release_object(previous.as_ptr()) };
        }
        match execute(instance, &generator_frame) {
            Ok(ExecOutcome::Yielded(value)) => Ok(GeneratorOutcome::Yielded(value)),
            Ok(ExecOutcome::Returned(value)) => {
                object.mark_finished();
                Ok(GeneratorOutcome::Returned(value_into_raw(instance, value)))
            }
            Err(error) => {
                object.mark_finished();
                Err(error)
            }
        }
    })();
    object.set_running(false);
    outcome
}

/// **A-2b**：`yield from` 委托链（**外→内**），链上**每层持一份引用**（`Drop` 全部归还）。
///
/// 先前只存裸指针、靠"每层被上一层帧值栈保活"—— 当前回卷顺序（只向 index-1 走、
/// 经过的层不再解引用）是安全的，但那是**隐式不变量**；这里改成显式持引用，
/// 以后若回卷顺序改动（例如回头读深层生成器）也不会 UAF。900 层也就 900 次 incref。
pub(crate) struct YieldFromChain<'a> {
    pub(crate) instance: &'a Instance,
    pub(crate) items: Vec<NonNull<Header>>,
}

impl<'a> YieldFromChain<'a> {
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    #[inline]
    pub(crate) fn get(&self, index: usize) -> NonNull<Header> {
        self.items[index]
    }

    pub(crate) fn last(&self) -> Option<NonNull<Header>> {
        self.items.last().copied()
    }
}

impl Drop for YieldFromChain<'_> {
    fn drop(&mut self) {
        for item in &self.items {
            // SAFETY: 每个条目都是本链新增的一份引用，这里归还。
            unsafe { self.instance.release_object(item.as_ptr()) };
        }
    }
}

/// **A-2b**：沿 `yield from` 委托链收集生成器（**外→内**；显式循环）。
///
/// `_PyGen_yf` 等价：生成器挂起于 `yield from` 时，被委托对象就是挂起点值栈 TOS
/// （`YIELD_VALUE` 已把让出值弹掉、`SEND` 把接收者留在下面）。只沿**生成器**走；
/// 普通子迭代器（`yield from [1, 2]`）到此为止 —— 其 throw/close 语义保持基线
/// （参照里对没有 `throw`／`close` 的子迭代器也是"把异常抛回本层"）。
///
/// 链长受 `recursion_limit` 约束（超限报可捕获 `RecursionError`）；本函数**不递归**。
pub(crate) fn yield_from_chain<'a>(
    instance: &'a Instance,
    generator: NonNull<Header>,
) -> Result<YieldFromChain<'a>, ExecError> {
    let limit = instance.recursion_limit();
    let generator_type = instance.hot_type(HotId::Generator);
    let mut items: Vec<NonNull<Header>> = Vec::new();
    let mut current = generator;
    loop {
        // SAFETY: current 存活（外层由调用方／上一层帧值栈保活），本链新增一份引用。
        unsafe { instance.incref_object(current.as_ptr()) };
        items.push(current);
        if items.len() > limit {
            // 未构造完成也要归还本链已加的引用。
            for item in &items {
                // SAFETY: 上面逐条新增。
                unsafe { instance.release_object(item.as_ptr()) };
            }
            return Err(instance
                .raise_builtin_error("RecursionError", "maximum recursion depth exceeded"));
        }
        // SAFETY: current 是生成器（调用方／下面的 subtype 检查保证），存活。
        let object = unsafe { &*current.as_ptr().cast::<GeneratorObject>() };
        // SAFETY: 帧由生成器持有，存活。
        let frame = unsafe { &*object.frame().as_ptr().cast::<Frame>() };
        // **只在挂起态**沿链走：执行中的帧 `suspended_yield_from` 可能是上次挂起的残值
        //（`Frame::resume` 现在会清它，这里再挡一道）；挂起时值栈在恢复点里，读恢复点栈顶。
        if !frame.is_suspended() || !frame.suspended_yield_from() {
            break;
        }
        let Some(receiver) = frame.suspended_stack_top(instance) else {
            break;
        };
        // SAFETY: receiver 在帧值栈上，存活。
        let receiver_type = unsafe { receiver.as_ref() }.ty();
        let Some(generator_type) = generator_type else {
            break;
        };
        if !instance.is_subtype(receiver_type, generator_type) {
            break;
        }
        // 已结束／正在执行的被委托生成器不再深入（交给它自己的 resume 语义）。
        // SAFETY: receiver 是生成器（subtype 检查）。
        let receiver_object = unsafe { &*receiver.as_ptr().cast::<GeneratorObject>() };
        if receiver_object.finished() || receiver_object.running() {
            break;
        }
        current = receiver;
    }
    Ok(YieldFromChain { instance, items })
}

/// **A-2b**：内层生成器已"返回"（`StopIteration.value`）⇒ 把父帧从 `yield from` 挂起点
/// 送到 `END_SEND`（值压栈、ip 指向 `SEND` 前向目标）并继续执行父帧。
///
/// `value` 是**新引用**（交给父帧值栈；失败路径归还）。
pub(crate) fn complete_yield_from<'a>(
    instance: &'a Instance,
    generator: NonNull<Header>,
    value: NonNull<Header>,
) -> Result<GeneratorOutcome, ExecError> {
    // SAFETY: generator 是链上存活的生成器。
    let object = unsafe { &*generator.as_ptr().cast::<GeneratorObject>() };
    let frame_header = object.frame();
    // SAFETY: 帧由生成器持有，存活；目标在挂起时由 `SEND` 记录。
    let target = unsafe { &*frame_header.as_ptr().cast::<Frame>() }.yield_from_return_target();
    let generator_frame = Owned::new(
        // SAFETY: 新增一份引用交给守卫。
        {
            unsafe { instance.incref_object(frame_header.as_ptr()) };
            frame_header.cast::<Frame>()
        },
        instance,
    );
    if generator_frame.get().is_suspended() {
        if let Err(error) = generator_frame.get().resume() {
            // SAFETY: 还没交给帧，value 仍归本函数。
            unsafe { instance.release_object(value.as_ptr()) };
            return Err(error.into());
        }
    }
    // **A-2b**：这里也在执行生成器体（把父帧送到 `END_SEND`）⇒ 与 `resume_generator` 一样
    // 记账 `running`（若父帧的代码里再操作自身，能按参照报 `ValueError: … already executing`）。
    object.set_running(true);
    generator_frame.get().set_instruction_pointer(target);
    // 值栈此时是 `[接收者]`；压上返回值后从 `END_SEND` 继续（它会把接收者收掉）。
    if let Err(error) = generator_frame.get().push(value) {
        // SAFETY: push 失败没接手 value。
        unsafe { instance.release_object(value.as_ptr()) };
        // 失败路径也要清 `running`（否则生成器永久 already executing）。
        object.set_running(false);
        return Err(error.into());
    }
    let outcome = match execute(instance, &generator_frame) {
        Ok(ExecOutcome::Yielded(value)) => Ok(GeneratorOutcome::Yielded(value)),
        Ok(ExecOutcome::Returned(value)) => {
            object.mark_finished();
            Ok(GeneratorOutcome::Returned(value_into_raw(instance, value)))
        }
        Err(error) => {
            object.mark_finished();
            Err(error)
        }
    };
    object.set_running(false);
    outcome
}

/// **A-2b**：`gen.throw(exc)` 的 PEP 380 链路由 —— 异常沿委托链送到**最内层**生成器的
/// 挂起点，再按"内层让出／返回／抛异常"逐层回卷（显式循环，不吃原生栈）。
pub(crate) fn generator_throw_through_yield_from<'a>(
    instance: &'a Instance,
    chain: &YieldFromChain<'a>,
    generator: NonNull<Header>,
    exception: NonNull<Header>,
) -> Result<GeneratorOutcome, ExecError> {
    if chain.len() == 1 {
        return resume_generator_with_raise(instance, generator, exception);
    }
    // **`close_on_genexit`**：`throw(GeneratorExit)` 先把子链关掉（参照 `gen_close_iter`），
    // 再把 `GeneratorExit` 抛进本层生成器。
    // SAFETY: exception 由调用方保证存活。
    let exception_type = unsafe { exception.as_ref() }.ty();
    let generator_exit = instance
        .hot_type(HotId::GeneratorExit)
        .expect("GeneratorExit 已登记");
    if instance.is_subtype(exception_type, generator_exit) {
        // 子链（被委托那一段）单独建一份链（RAII 持有引用），按 `gen_close_iter` 关掉。
        let sub = yield_from_chain(instance, chain.get(1))?;
        match generator_close_through_yield_from(instance, &sub) {
            Ok(outcome) => {
                // 子链正常关掉 ⇒ 照 `gen_close_iter` 把 `GeneratorExit` 抛进本层。
                // `close` 的返回值（内层 return 值）对 `throw(GeneratorExit)` 无意义 ⇒ 归还。
                if let GeneratorOutcome::Returned(value) = outcome {
                    // SAFETY: value 是 close 路由交出的新引用。
                    unsafe { instance.release_object(value.as_ptr()) };
                }
                return resume_generator_with_raise(instance, generator, exception);
            }
            Err(ExecError::Raised { exception: raised }) => {
                // 子链关闭途中抛出其它异常 ⇒ 抛进本层挂起点（本层的 except 可接住）。
                let pointer = raised.get();
                let outcome = resume_generator_with_raise(instance, generator, pointer);
                raised.discard();
                return outcome;
            }
            Err(other) => return Err(other),
        }
    }
    let mut outcome =
        resume_generator_with_raise(instance, chain.last().expect("链非空"), exception);
    for index in (0..chain.len() - 1).rev() {
        let parent = chain.get(index);
        outcome = match outcome {
            Ok(GeneratorOutcome::Yielded(value)) => {
                // 内层让出的值就是本次 `throw` 的返回值（外层各层保持挂起）。
                return Ok(GeneratorOutcome::Yielded(value));
            }
            Ok(GeneratorOutcome::Returned(value)) => {
                complete_yield_from(instance, parent, value)
            }
            Err(ExecError::Raised { exception: raised }) => {
                // SAFETY: raised 持有存活异常对象。
                let raised_type = unsafe { raised.get().as_ref() }.ty();
                let stop_iteration = instance
                    .hot_type(HotId::StopIteration)
                    .expect("StopIteration 已登记");
                if instance.is_subtype(raised_type, stop_iteration) {
                    // 内层逃出的 `StopIteration` ⇒ 外层 `yield from` 以它的 `value` 完成。
                    // SAFETY: 类型已确认。
                    let value = unsafe {
                        &*raised.get().as_ptr().cast::<ExceptionObject>()
                    }
                    .args()
                    .first()
                    .copied();
                    let value = match value {
                        Some(value) => {
                            // SAFETY: 值由异常对象持有，新增一份交给父帧。
                            unsafe { instance.incref_object(value.as_ptr()) };
                            value
                        }
                        None => instance.new_none(),
                    };
                    raised.discard();
                    complete_yield_from(instance, parent, value)
                } else {
                    // 其余异常：在父帧挂起点重抛（父帧的 try/except 能接住）。
                    let pointer = raised.get();
                    let result = resume_generator_with_raise(instance, parent, pointer);
                    raised.discard();
                    result
                }
            }
            Err(other) => return Err(other),
        };
    }
    outcome
}

/// **A-2b**：`gen.close()` 的 PEP 380 链路由 —— 从**最内层**开始逐层收 `GeneratorExit`
/// （显式循环、不吃原生栈；顺序＝最内层 `finally` 先、再逐层向外）。
///
/// 返回 `GeneratorOutcome::Returned(value)` 表示 `close()` 的返回值（最外层关掉时的返回值）；
/// "关闭中又让出" 照参照报 `RuntimeError: generator ignored GeneratorExit`。
pub(crate) fn generator_close_through_yield_from<'a>(
    instance: &'a Instance,
    chain: &YieldFromChain<'a>,
) -> Result<GeneratorOutcome, ExecError> {
    if chain.len() == 1 {
        // 防御性：单层不应走这里；按"抛 GeneratorExit"一层的语义处理。
        return close_one_generator(instance, chain.get(0));
    }
    let generator_exit = instance
        .hot_type(HotId::GeneratorExit)
        .expect("GeneratorExit 已登记");
    // 一份 `GeneratorExit` 新引用，循环里每次借给 `resume_generator_with_raise`。
    let exit = crate::raise_guard::PendingRef::from_owned(
        instance,
        crate::builtin_objects::exception_instance(instance, "GeneratorExit", Vec::new()),
    );
    // 待注入外层的异常：`None` ⇒ `GeneratorExit`；`Some` ⇒ 内层关闭途中抛出的其它异常。
    let mut pending: Option<crate::raise_guard::RaiseRef> = None;
    let mut result: Option<NonNull<Header>> = None;
    for index in (0..chain.len()).rev() {
        let level = chain.get(index);
        let outermost = index == 0;
        let pointer = match &pending {
            Some(raised) => raised.get(),
            None => exit.get().expect("GeneratorExit 存活"),
        };
        let outcome = resume_generator_with_raise(instance, level, pointer);
        // 旧 pending 已借出且不再需要（下面按本轮结果重设）。
        if let Some(previous) = pending.take() {
            previous.discard();
        }
        match outcome {
            Ok(GeneratorOutcome::Yielded(value)) => {
                // 关闭中又让出 ⇒ `RuntimeError: generator ignored GeneratorExit`。
                // SAFETY: value 是新引用，用不上了。
                unsafe { instance.release_object(value.as_ptr()) };
                let error = ExecError::Raised {
                    exception: crate::raise_guard::RaiseRef::from_owned(
                        instance,
                        crate::builtin_objects::exception_instance(
                            instance,
                            "RuntimeError",
                            vec![instance.new_str("generator ignored GeneratorExit")],
                        ),
                    ),
                };
                if outermost {
                    return Err(error);
                }
                if let ExecError::Raised { exception } = error {
                    pending = Some(exception);
                }
            }
            Ok(GeneratorOutcome::Returned(value)) => {
                if outermost {
                    result = Some(value);
                } else {
                    // SAFETY: 内层的关闭返回值对整条链无意义（参照同样丢弃）。
                    unsafe { instance.release_object(value.as_ptr()) };
                }
            }
            Err(ExecError::Raised { exception: raised }) => {
                // SAFETY: raised 持有存活异常对象。
                let raised_type = unsafe { raised.get().as_ref() }.ty();
                if instance.is_subtype(raised_type, generator_exit) {
                    // 正常关闭：继续向外抛 `GeneratorExit`。
                    raised.discard();
                } else if instance.type_name(raised_type) == "StopIteration" {
                    // 参照口径：`StopIteration` ⇒ 取它的值当 close 的返回值。
                    // SAFETY: 类型身份已确认。
                    let value = unsafe {
                        &*raised.get().as_ptr().cast::<ExceptionObject>()
                    }
                    .args()
                    .first()
                    .copied();
                    let value = match value {
                        Some(value) => {
                            // SAFETY: 值由异常对象持有，新增一份。
                            unsafe { instance.incref_object(value.as_ptr()) };
                            value
                        }
                        None => instance.new_none(),
                    };
                    raised.discard();
                    if outermost {
                        result = Some(value);
                    } else {
                        // SAFETY: 内层返回值丢弃。
                        unsafe { instance.release_object(value.as_ptr()) };
                    }
                } else if outermost {
                    return Err(ExecError::Raised { exception: raised });
                } else {
                    // 关闭途中的其它异常 ⇒ 抛进外层挂起点（外层 try/except 能接住）。
                    pending = Some(raised);
                }
            }
            Err(other) => return Err(other),
        }
    }
    let value = result.unwrap_or_else(|| instance.new_none());
    Ok(GeneratorOutcome::Returned(value))
}

/// 单层 `close()` 的兜底路径（链路由的防御分支；语义同 `generator_close_native`）。
pub(crate) fn close_one_generator(
    instance: &Instance,
    generator: NonNull<Header>,
) -> Result<GeneratorOutcome, ExecError> {
    let exit = crate::raise_guard::PendingRef::from_owned(
        instance,
        crate::builtin_objects::exception_instance(instance, "GeneratorExit", Vec::new()),
    );
    match resume_generator_with_raise(instance, generator, exit.get().expect("GeneratorExit 存活")) {
        Ok(GeneratorOutcome::Yielded(value)) => {
            // SAFETY: value 是新引用。
            unsafe { instance.release_object(value.as_ptr()) };
            Err(crate::executor::runtime::raise_builtin(
                instance,
                "RuntimeError",
                "generator ignored GeneratorExit",
            ))
        }
        Ok(outcome) => Ok(outcome),
        Err(ExecError::Raised { exception }) => {
            // SAFETY: exception 是存活对象。
            let ty = unsafe { exception.get().as_ref() }.ty();
            let generator_exit = instance
                .hot_type(HotId::GeneratorExit)
                .expect("GeneratorExit 已登记");
            if instance.is_subtype(ty, generator_exit) {
                exception.discard();
                Ok(GeneratorOutcome::Returned(instance.new_none()))
            } else {
                Err(ExecError::Raised { exception })
            }
        }
        Err(other) => Err(other),
    }
}

/// 跑一段 code object，直到 `RETURN_VALUE`。
///
/// **BC-42**：指令指针沿途写回帧（码元单位），因此挂起／恢复有据可依。
/// **当前全局映射的 RAII 守卫**（第 156 轮）：`Drop` 时恢复上一格 ✓ ⇒ `execute` 里**任何**提前返回
/// （含 `?`）都安全 ✓（生成器挂起返回时也算「本帧不活跃」✓，恢复正是对的 ✓）。
/// **当前帧的 RAII 守卫** ✓（第 230 轮）：与全局映射那只**同款** ✓ —— 进帧时公布、出帧时还原 ✓。
/// **异常状态的 RAII 守卫**（round 62）：进入 `execute` 记下当前深度，退出时截断回去 ✓。
///
/// `Drop` 覆盖**所有**退出路径（正常返回、异常逃逸、生成器挂起、以及 `?` 提前返回 ✓）。
pub(crate) struct ExceptionStateGuard<'a> {
    pub(crate) instance: &'a Instance,
    pub(crate) depth: usize,
}

impl<'a> ExceptionStateGuard<'a> {
    pub(crate) fn  install(instance: &'a Instance) -> Self {
        Self {
            instance,
            depth: instance.exception_depth(),
        }
    }
}

impl Drop for ExceptionStateGuard<'_> {
    fn drop(&mut self) {
        self.instance.truncate_exception_state(self.depth);
    }
}

pub(crate) struct CurrentFrameGuard<'a> {
    pub(crate) instance: &'a Instance,
    pub(crate) previous: Option<NonNull<Header>>,
}

impl<'a> CurrentFrameGuard<'a> {
    pub(crate) fn  install(instance: &'a Instance, frame: Option<NonNull<Header>>) -> Self {
        // **调用栈**（第 617 轮 ✓）：`sys._getframemodulename(1)` 要回到调用者那一帧 ✓。
        if let Some(entered) = frame {
            // **`f_back` 链**（task-43）：入帧时把**当前（调用者）帧**接上 ✓ ——
            // `entered` 帧接手一份**新引用** ✓ ⇒ 调用者返回后捕获的帧仍能读 `f_back` ✓
            //（参照同款；帧链无环 ⇒ 不会成环 ✓）。生成器恢复时按"本次恢复者"重接 ✓。
            if let Some(caller) = instance.current_frame() {
                if caller != entered {
                    // SAFETY: caller 是当前执行的帧，存活；`entered` 是即将执行的帧，存活。
                    let entered_ref = unsafe { &*entered.as_ptr().cast::<crate::frame::Frame>() };
                    // SAFETY: 同上 —— 帧要自己那份引用。
                    unsafe { instance.incref_object(caller.as_ptr()) };
                    if let Some(previous) = entered_ref.set_f_back(Some(caller)) {
                        // SAFETY: 被顶下来的那份由本帧交出。
                        unsafe { instance.release_object(previous.as_ptr()) };
                    }
                }
            }
            crate::builtin_objects::push_frame(entered);
        }
        let previous = instance.set_current_frame(frame);
        Self { instance, previous }
    }
}

impl Drop for CurrentFrameGuard<'_> {
    fn drop(&mut self) {
        if self.instance.current_frame().is_some() {
            crate::builtin_objects::pop_frame();
        }
        self.instance.set_current_frame(self.previous);
    }
}

pub(crate) struct CurrentGlobalsGuard<'a> {
    pub(crate) instance: &'a Instance,
    pub(crate) previous: Option<NonNull<Header>>,
}

impl<'a> CurrentGlobalsGuard<'a> {
    pub(crate) fn  install(instance: &'a Instance, globals: Option<NonNull<Header>>) -> Self {
        let previous = instance.set_current_globals(globals);
        Self { instance, previous }
    }
}

impl Drop for CurrentGlobalsGuard<'_> {
    fn drop(&mut self) {
        self.instance.set_current_globals(self.previous);
    }
}

/// B Phase2：全量帧链 vs 轻量（只维护 `current_frame`，省 `f_back`／`push_frame`）。
pub(crate) enum FrameChainGuard<'a> {
    Full(CurrentFrameGuard<'a>),
    Light {
        instance: &'a Instance,
        previous: Option<NonNull<Header>>,
    },
}

impl<'a> FrameChainGuard<'a> {
    /// 装全量帧链（生成器／委托／追踪／首次需要 `f_back` 时）。
    pub(crate) fn  full(instance: &'a Instance, frame: Option<NonNull<Header>>) -> Self {
        Self::Full(CurrentFrameGuard::install(instance, frame))
    }

    /// 轻量：仍接 `f_back`（`sys._getframe().f_back` 正确），但跳过 `push_frame` 侧车栈。
    pub(crate) fn  light(instance: &'a Instance, frame: Option<NonNull<Header>>) -> Self {
        if let Some(entered) = frame {
            if let Some(caller) = instance.current_frame() {
                if caller != entered {
                    // SAFETY: caller／entered 均为存活帧。
                    let entered_ref = unsafe { &*entered.as_ptr().cast::<crate::frame::Frame>() };
                    unsafe { instance.incref_object(caller.as_ptr()) };
                    if let Some(previous) = entered_ref.set_f_back(Some(caller)) {
                        unsafe { instance.release_object(previous.as_ptr()) };
                    }
                }
            }
        }
        let previous = instance.set_current_frame(frame);
        Self::Light { instance, previous }
    }
}

impl Drop for FrameChainGuard<'_> {
    fn drop(&mut self) {
        match self {
            // `CurrentFrameGuard` 的 Drop 在字段析构时跑。
            Self::Full(_guard) => {}
            Self::Light { instance, previous } => {
                instance.set_current_frame(*previous);
            }
        }
    }
}

