// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **专用推进分支链**（round 145 提取）：只有"有专用分支"的迭代器类型才走这里 ✓
/// （调用方先用 [`Instance::is_dedicated_iterator_type`] 一次哈希查过滤 ✓ —— 普通
/// `list_iterator`／`range_iterator` 不再逐个比 20+ 内建名 ✗）。
pub(crate) fn advance_dedicated(
    instance: &Instance,
    iterator: NonNull<Header>,
    opcode: u8,
    depth: usize,
) -> Option<Result<Option<NonNull<Header>>, ExecError>> {
    // SAFETY: iterator 是存活对象（调用方已确认是迭代器）✓。
    let ty = unsafe { iterator.as_ref() }.ty();
    if instance.hot_type_is(HotId::ListReverseIterator, ty) {
        return Some(advance_list_reverseiterator(instance, iterator, opcode));
    }
    if instance.hot_type_is(HotId::Reversed, ty) {
        return Some(advance_reversed(instance, iterator, opcode));
    }
    if instance.hot_type_is(HotId::Count, ty) {
        return Some(advance_count(instance, iterator, opcode));
    }
    if instance.hot_type_is(HotId::Repeat, ty) {
        return Some(advance_repeat(instance, iterator, opcode));
    }
    // **`range()` 的两种迭代器也走这条分支** ✓（第 228 轮 ✗）：它们是**同一份载荷**（`ItStateObject` ✓）
    // ⇒ 只是**类型名**不同 ✓（参照分 `range_iterator`／`longrange_iterator` ✓）⇒ 这里必须一并认 ✓，
    // 否则改型之后会掉进 `__next__` 协议 ⇒ 迭代当场失败 ✗（实测：语料三条变红 ✓）。
    if instance.hot_type_is(HotId::Islice, ty)
        || instance.hot_type_is(HotId::RangeIterator, ty)
        || instance.hot_type_is(HotId::LongRangeIterator, ty) {
        return Some(advance_islice(instance, iterator, opcode, depth));
    }
    if instance.hot_type_is(HotId::Product, ty) {
        return Some(advance_product(instance, iterator, opcode));
    }
    if instance.hot_type_is(HotId::Permutations, ty) {
        return Some(advance_permutations(instance, iterator, opcode));
    }
    if instance.hot_type_is(HotId::Compress, ty) {
        return Some(advance_compress(instance, iterator, opcode, depth));
    }
    if instance.hot_type_is(HotId::Combinations, ty)
        || instance.hot_type_is(HotId::CombinationsWithReplacement, ty) {
        return Some(advance_combinations(instance, iterator, opcode));
    }
    if instance.hot_type_is(HotId::Zip, ty) {
        return Some(advance_zip(instance, iterator, opcode, depth));
    }
    // **内建 `map`／`filter`**（`P3-41` round 41）：参照里它们是**惰性迭代器** ✓。
    if instance.hot_type_is(HotId::Map, ty) {
        return Some(advance_map(instance, iterator, opcode, depth));
    }
    if instance.hot_type_is(HotId::Filter, ty) {
        return Some(advance_filter(instance, iterator, opcode, depth));
    }
    if instance.hot_type_is(HotId::ZipLongest, ty) {
        return Some(advance_zip_longest(instance, iterator, opcode, depth));
    }
    if instance.hot_type_is(HotId::Pairwise, ty) {
        return Some(advance_pairwise(instance, iterator, opcode, depth));
    }
    if instance.hot_type_is(HotId::Batched, ty) {
        return Some(advance_batched(instance, iterator, opcode, depth));
    }
    if instance.hot_type_is(HotId::Cycle, ty) {
        return Some(advance_cycle(instance, iterator, opcode, depth));
    }
    if instance.hot_type_is(HotId::Accumulate, ty) {
        return Some(advance_accumulate(instance, iterator, opcode, depth));
    }
    if instance.hot_type_is(HotId::Starmap, ty) {
        return Some(advance_starmap(instance, iterator, opcode, depth));
    }
    if instance.hot_type_is(HotId::Takewhile, ty)
        || instance.hot_type_is(HotId::Dropwhile, ty)
        || instance.hot_type_is(HotId::Filterfalse, ty) {
        return Some(advance_takewhile(instance, iterator, opcode, depth));
    }
    if instance.hot_type_is(HotId::Chain, ty) {
        return Some(advance_chain(instance, iterator, opcode, depth));
    }
    None
}

#[inline]
pub(crate) fn advance_iterator(
    instance: &Instance,
    iterator: NonNull<Header>,
    opcode: u8,
) -> Result<Option<NonNull<Header>>, ExecError> {
    advance_iterator_at(instance, iterator, opcode, 0)
}

/// **A-4 P3**：该迭代器的 `__next__` 是否是**用户脚本函数**（走挂起内核的判据；
/// 内建迭代器的 `__next__` 是原生槽 ⇒ 返回 false，仍走原路径）。
pub(crate) fn user_next_is_script(instance: &Instance, iterator: NonNull<Header>) -> bool {
    let ty = instance.type_of(iterator);
    // **热路径快筛**：内建迭代器（list／range／str 等）不是用户类型 ⇒ 一次判定就跳过，
    // 不做 `__next__` 的 MRO 查找（P3 首版在 `for` 热循环里每轮查一次 ⇒ bench 回退）。
    if !instance.is_user_type_object(ty) {
        return false;
    }
    instance
        .type_lookup(ty, "__next__")
        .is_some_and(|found| instance.type_name(instance.type_of(found)) == "function")
}

/// **A-4 P3**：该对象的 `__iter__` 是否是**用户脚本函数**（`GET_ITER` 挂起判据）。
pub(crate) fn user_iter_is_script(instance: &Instance, iterable: NonNull<Header>) -> bool {
    let ty = instance.type_of(iterable);
    if !instance.is_user_type_object(ty) {
        return false;
    }
    instance
        .type_lookup(ty, "__iter__")
        .is_some_and(|found| instance.type_name(instance.type_of(found)) == "function")
}

/// **`next(iterator[, default])` 的推进语义**（round 294 旧 bug 修 —— `next(gen)` 丢掉
/// `StopIteration.value`）。
///
/// 与 [`advance_iterator`] 的唯一差别是"**耗尽时怎么处置 `StopIteration`**"：
/// - **内建迭代器**耗尽（`tp_iternext` 返回 NULL 的口径）⇒ `Ok(None)`，由本函数造
///   **无实参**的 `StopIteration()` ⇒ `.value is None`、`args == ()`（与参照一致 ✓）；
/// - **`__next__` 协议**（生成器／用户迭代器）抛 `StopIteration`：
///   - 无 `default` ⇒ 把那个异常**原样抛回**：`.value`＝生成器 `return` 值（无 `return` ⇒
///     `None`），`args`／子类／异常身份都不丢 ✓ —— 参照就是"传播同一个异常对象"；
///   - 有 `default` ⇒ 吞掉它（连 `pending_exception` 槽那份一起还，round 169 口径）并交
///     `default` ✓。
/// - 其余错误原样上抛；`for` 循环**不走这里**（它不需要 `.value`，见 [`advance_iterator`]）。
pub fn next_value(
    instance: &Instance,
    iterator: NonNull<Header>,
    default: Option<NonNull<Header>>,
) -> Result<NonNull<Header>, ExecError> {
    // SAFETY: iterator 是存活对象（调用方契约同 `advance_iterator`）。
    let ty = unsafe { iterator.as_ref() }.ty();
    // **A-4 P3c**：`next(gen)`／`next(gen, default)` 且外层字节码 CALL 直命中内建 `next`
    // ⇒ 生成器帧作为**委托帧**交给驱动（不再 `resume_generator → execute`）。
    if ty == instance.hot_type(HotId::Generator).expect("generator 已登记")
        && crate::executor::call::outer_call_is_builtin_next(instance)
    {
        // SAFETY: 类型身份刚确认。
        let generator = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::GeneratorObject>() };
        if !generator.finished() {
            if generator.running() {
                let word = instance.type_name(ty);
                return Err(crate::executor::runtime::raise_builtin(
                    instance,
                    "ValueError",
                    &format!("{word} already executing"),
                ));
            }
            if instance.enter_call().is_err() {
                return Err(instance.raise_builtin_error(
                    "RecursionError",
                    "maximum recursion depth exceeded",
                ));
            }
            generator.set_running(true);
            // SAFETY: iterator 由调用方保证存活；委托帧新增一份。
            unsafe { instance.incref_object(iterator.as_ptr()) };
            let sent = instance.retain(instance.singletons().none());
            let default = default.map(|value| {
                // SAFETY: 默认值由调用方保证存活；完成模式新增一份。
                unsafe { instance.incref_object(value.as_ptr()) };
                value
            });
            return Err(ExecError::DeferredGeneratorNext {
                generator: iterator,
                sent,
                default,
            });
        }
    }
    if is_iterator_type(instance, ty) {
        return match advance_iterator(instance, iterator, 0)? {
            Some(item) => Ok(item),
            None => match default {
                Some(default) => Ok(default),
                // **无实参**的 `StopIteration()`（`.value is None`）；走公共构造函数 ⇒ 与旧路径
                // 同样挂回溯／写 `pending_exception` 槽（`args` 由 `['']` 改成 `[]` 才是修的那一格）。
                None => Err(crate::executor::raise_builtin_with_args_public(
                    instance,
                    "StopIteration",
                    Vec::new(),
                )),
            },
        };
    }
    // **A-4 P3b2b-1b-②**：FilterLike 脚本谓词链的 `next(it[,default])` 走 ChainPlan 续点。
    if filterlike_has_script(instance, iterator, 0)
        && crate::executor::call::outer_call_is_builtin_next(instance)
    {
        return next_filterlike_plan(instance, iterator, default);
    }
    // **A-4 P3**：用户脚本 `__next__` 且外层字节码 CALL 直命中内建 `next` ⇒ 把脚本帧交给驱动
    // （完成模式：正常返回即 `next()` 结果；带 `default` 时 `StopIteration` 由驱动换成默认值）。
    if user_next_is_script(instance, iterator)
        && crate::executor::call::outer_call_is_builtin_next(instance)
    {
        let Some(caller) = instance.current_frame() else {
            unreachable!("outer_call_is_builtin_next 已确认存在当前帧");
        };
        // SAFETY: 当前帧是正在执行本次调用的帧，帧存活。
        let frame = unsafe { &*caller.as_ptr().cast::<crate::frame::Frame>() };
        match default {
            Some(default) => {
                // SAFETY: default 由调用方保证存活；完成模式新增一份引用。
                unsafe { instance.incref_object(default.as_ptr()) };
                frame.set_call_completion(crate::frame::CallCompletion::NextDefault(default));
            }
            None => frame.set_call_completion(crate::frame::CallCompletion::Result),
        }
        let result = call_next_method(instance, iterator, 0);
        // 未消费（理论上脚本函数一定会消费；防御）⇒ 归还默认值并清位。
        frame.clear_call_completion(instance);
        return result;
    }
    match call_next_method(instance, iterator, 0) {
        Ok(value) => Ok(value),
        Err(ExecError::Raised { exception }) => {
            // SAFETY: exception 是存活对象。
            let raised = unsafe { exception.get().as_ref() }.ty();
            let stop = instance.hot_type(HotId::StopIteration).expect("StopIteration 已登记");
            if !instance.is_subtype(raised, stop) {
                return Err(ExecError::Raised { exception });
            }
            match default {
                Some(default) => {
                    // 吞异常要连 `pending_exception` 槽那份一起还（round 169 的真 bug 口径）。
                    exception.discard();
                    Ok(default)
                }
                // **原样抛回**：生成器 `return x` 的 `x` 就是 `StopIteration.value`（`args[0]`）✓。
                None => Err(ExecError::Raised { exception }),
            }
        }
        Err(other) => Err(other),
    }
}

/// **A-4 P3b2b-1b-②**：`next(FilterLike/starmap 脚本回调链[, default])` 的挂起推进。
pub(crate) fn next_filterlike_plan(
    instance: &Instance,
    iterator: NonNull<Header>,
    default: Option<NonNull<Header>>,
) -> Result<NonNull<Header>, ExecError> {
    let default = default.map(|value| instance.retain(value));
    let plan = crate::builtin_objects::chain_plan::ChainPlan::new(instance, iterator)?;
    drive_next_filterlike(instance, plan, default, None)
}

pub(crate) fn drive_next_filterlike(
    instance: &Instance,
    mut plan: crate::builtin_objects::chain_plan::ChainPlan,
    mut default: Option<NonNull<Header>>,
    mut decision: Option<crate::builtin_objects::chain_plan::ChainDecision>,
) -> Result<NonNull<Header>, ExecError> {
    use crate::builtin_objects::chain_plan::{ChainDecision, ChainKind, ChainStep};
    loop {
        let step = match plan.step(instance, decision) {
            Ok(step) => step,
            Err(error) => {
                plan.release(instance);
                if let Some(default) = default {
                    unsafe { instance.release_object(default.as_ptr()) };
                }
                return Err(error);
            }
        };
        match step {
            ChainStep::NeedCall { level, args } => {
                let Some(callable) = plan.callable(level) else {
                    return Err(ExecError::Unsupported { opcode: 0, what: "ChainCall 缺 callable" });
                };
                let is_filter = matches!(plan.kind_at(level), ChainKind::Filter { .. });
                let Some(caller) = instance.current_frame() else {
                    for arg in args { unsafe { instance.release_object(arg.as_ptr()) }; }
                    plan.release(instance);
                    if let Some(default) = default {
                        unsafe { instance.release_object(default.as_ptr()) };
                    }
                    return Err(ExecError::Unsupported { opcode: 0, what: "next ChainPlan 缺少当前帧" });
                };
                // SAFETY: caller 正在执行本次 next 调用。
                let caller = unsafe { &*caller.as_ptr().cast::<crate::frame::Frame>() };
                caller.set_native_plan(crate::frame::NativePlan::ChainNext { plan, default });
                caller.set_call_completion(crate::frame::CallCompletion::NativeChild);
                match crate::executor::call::call_callable(instance, callable, None, args, Vec::new(), 0) {
                    Err(crate::ExecError::DeferredScriptCall {
                        frame,
                        result_override,
                        next_default,
                        text_label,
                        native_child: true,
                    }) => {
                        return Err(crate::ExecError::DeferredScriptCall {
                            frame,
                            result_override,
                            next_default,
                            text_label,
                            native_child: true,
                        });
                    }
                    Err(error) => {
                        caller.clear_call_completion(instance);
                        caller.clear_native_plan(instance);
                        return Err(error);
                    }
                    Ok(value) => {
                        let next_decision = if is_filter {
                            match instance.truthiness_of(value) {
                                Ok(truthy) => {
                                    unsafe { instance.release_object(value.as_ptr()) };
                                    ChainDecision::Predicate(truthy)
                                }
                                Err(error) => {
                                    unsafe { instance.release_object(value.as_ptr()) };
                                    caller.clear_call_completion(instance);
                                    caller.clear_native_plan(instance);
                                    return Err(error);
                                }
                            }
                        } else {
                            ChainDecision::Callback(value)
                        };
                        caller.clear_call_completion(instance);
                        match caller.take_native_plan() {
                            Some(crate::frame::NativePlan::ChainNext { plan: next, default: next_default }) => {
                                plan = next;
                                default = next_default;
                            }
                            _ => unreachable!("刚存 ChainNext"),
                        }
                        decision = Some(next_decision);
                    }
                }
            }
            ChainStep::Item(item) => {
                plan.release(instance);
                if let Some(default) = default {
                    unsafe { instance.release_object(default.as_ptr()) };
                }
                return Ok(item);
            }
            ChainStep::Exhausted => {
                plan.release(instance);
                return match default {
                    Some(default) => Ok(default),
                    None => Err(crate::executor::raise_builtin_with_args_public(
                        instance,
                        "StopIteration",
                        Vec::new(),
                    )),
                };
            }
        }
    }
}

/// driver 续跑：脚本回调子帧返回的对象 → 按 awaiting 帧 kind 包 Predicate/Callback。
pub(crate) fn resume_next_filterlike(
    instance: &Instance,
    plan: crate::builtin_objects::chain_plan::ChainPlan,
    default: Option<NonNull<Header>>,
    raw: NonNull<Header>,
) -> Result<NonNull<Header>, ExecError> {
    use crate::builtin_objects::chain_plan::{ChainDecision, ChainKind};
    let decision = match plan.awaiting_kind() {
        Some(ChainKind::Filter { .. }) => match instance.truthiness_of(raw) {
            Ok(truthy) => {
                unsafe { instance.release_object(raw.as_ptr()) };
                ChainDecision::Predicate(truthy)
            }
            Err(error) => {
                unsafe { instance.release_object(raw.as_ptr()) };
                plan.release(instance);
                if let Some(default) = default {
                    unsafe { instance.release_object(default.as_ptr()) };
                }
                return Err(error);
            }
        },
        Some(ChainKind::StarMap) | Some(ChainKind::Accumulate { .. }) => ChainDecision::Callback(raw),
        None => {
            unsafe { instance.release_object(raw.as_ptr()) };
            plan.release(instance);
            if let Some(default) = default {
                unsafe { instance.release_object(default.as_ptr()) };
            }
            return Err(ExecError::Unsupported { opcode: 0, what: "ChainNext 无 awaiting" });
        }
    };
    drive_next_filterlike(instance, plan, default, Some(decision))
}

/// 带**原生递归深度**的迭代器推进（内建迭代器链／trampoline 之前；A-0）。
///
/// 嵌套内建迭代器（`map(map(...))`、`zip`、`islice` 等）靠本函数递归推进；超过
/// `recursion_limit` ⇒ 可捕获 `RecursionError`（不再让原生栈溢出 abort）。
pub(crate) fn advance_iterator_at(
    instance: &Instance,
    iterator: NonNull<Header>,
    opcode: u8,
    depth: usize,
) -> Result<Option<NonNull<Header>>, ExecError> {
    if depth > instance.recursion_limit() {
        return Err(crate::executor::native_recursion_error(instance));
    }
    // SAFETY: iterator 是存活对象。
    let ty = unsafe { iterator.as_ref() }.ty();
    // **A-4 P3／A-3**：`map`／`filter` 链用**堆上显式 worklist** 推进（不再逐层原生递归）：
    // 深链（`map(f, map(f, ...))`／`filter(p, filter(...))`）不吃原生栈；`recursion_limit`
    // 仍按"链深"守（1200 层照旧可捕获 `RecursionError`，A-0 口径不变）。
    if instance.hot_type_is(HotId::Map, ty)
        || instance.hot_type_is(HotId::Filter, ty)
        || instance.hot_type_is(HotId::Zip, ty)
        || instance.hot_type_is(HotId::Islice, ty)
        || instance.hot_type_is(HotId::ZipLongest, ty)
        || instance.hot_type_is(HotId::Chain, ty)
        || instance.hot_type_is(HotId::Pairwise, ty)
        || instance.hot_type_is(HotId::Batched, ty)
        || instance.hot_type_is(HotId::Cycle, ty)
    {
        return advance_chain_worklist(instance, iterator, opcode, depth);
    }
    if !is_iterator_type(instance, ty) {
        // 不是内建迭代器 ⇒ 走 **`__next__` 协议**（`OM-11` 的属性通道）；
        // 耗尽（`StopIteration`）与参照一致地给 `None`（结束值在**这里不要**：`for` 循环不用
        // `.value`；`next()` 走 [`next_value`]，那里把异常原样抛回、`.value` 不丢）。
        return match call_next_method(instance, iterator, opcode) {
            Ok(value) => Ok(Some(value)),
            Err(ExecError::Raised { exception }) => {
                // SAFETY: exception 是存活对象。
                let raised = unsafe { exception.get().as_ref() }.ty();
                if instance.is_subtype(raised, instance.hot_type(HotId::StopIteration).expect("StopIteration 已登记")) {
                    // **吞异常要连 `pending_exception` 槽那份一起还**（round 169）：`raise()` 给槽加过
                    // 一份保活；只还 `Err` 那份 ⇒ 槽永久钉住"异常＋回溯＋帧" ✗（`discard_raised` 一处真相 ✓）。
                    exception.discard();
                    Ok(None)
                } else {
                    Err(ExecError::Raised { exception })
                }
            }
            Err(other) => Err(other),
        };
    }
    // **`range` 迭代器快路径**（round 145 性能）：`for i in range(N)` 是最高频循环 ⇒ 先直接认
    // 两种 range 迭代器（类型名 O(1) 查）再走专用分支过滤 ✓（先前要过 6+ 个内建名比较 ✗）。
    if instance.hot_type_is(HotId::RangeIterator, ty)
        || instance.hot_type_is(HotId::LongRangeIterator, ty)
    {
        return advance_islice(instance, iterator, opcode, depth);
    }
    // **专用分支过滤**（round 145 性能）：普通迭代器一次哈希查就跳过整条链 ✓。
    if instance.is_dedicated_iterator_type(ty) {
        if let Some(result) = advance_dedicated(instance, iterator, opcode, depth) {
            return result;
        }
    }
    // **序列协议迭代器**（round 85）：`target[index]`（走**属性通道** ⇒ 用户的 `__getitem__` ✓），
    // `IndexError` ⇒ 耗尽（结果不再交出）✓；下标只在**成功**后推进 ✓。
    if instance.hot_type_is(HotId::Iterator, ty) {
        let object = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::SequenceIteratorObject>() };
        // **耗尽后永久耗尽**（round 187）：参照撞过 `IndexError` 后不再取下标 ✓
        //（`test_iter.test_sinkstate_sequence`：耗尽后把 `a.n` 改大也必须是 `[]` ✓）。
        if object.exhausted() {
            return Ok(None);
        }
        let target = object.target();
        let index = object.index();
        let key = instance.new_int(index as i64);
        let outcome = crate::executor::subscript::subscript_read(instance, target, key);
        release(instance, key);
        return match outcome {
            Ok(value) => {
                object.set_index(index + 1);
                Ok(Some(value))
            }
            Err(ExecError::Raised { exception }) => {
                let raised = unsafe { exception.get().as_ref() }.ty();
                let index_error = instance.hot_type(HotId::IndexError).expect("IndexError 已登记");
                // **`StopIteration` 也当耗尽**（round 187）：序列协议里 `__getitem__` 抛
                // `StopIteration` 的旧式序列照参照**结束循环** ✓（`test_iter.test_stop_sequence` ✓）。
                let stop_iteration = instance
                    .hot_type(HotId::StopIteration)
                    .expect("StopIteration 在引导期已登记");
                if instance.is_subtype(raised, index_error)
                    || instance.is_subtype(raised, stop_iteration)
                {
                    exception.discard();
                    // **标记永久耗尽**（round 187）。
                    object.set_exhausted();
                    Ok(None)
                } else {
                    Err(ExecError::Raised { exception })
                }
            }
            Err(other) => Err(other),
        };
    }
    // **`iter(callable, sentinel)`**（round 85）：每步调 `callable()`，结果 `== sentinel` ⇒ 耗尽
    // （**结果本身不再交出** ✓；参照 `callable_iterator` ✓）。两个字段是自有引用、指向迭代器外，
    // 载荷与 `IteratorObject` 不同 ⇒ 必须在通用强转**之前**分派 ✓。
    if instance.hot_type_is(HotId::CallableIterator, ty) {
        let object = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::CallableIteratorObject>() };
        // **耗尽后永久耗尽**（round 187）：参照撞到哨兵后不再调 callable ✓
        //（`test_iter.test_sinkstate_callable` 的第二次 `list(b) == []` ✓）。
        if object.exhausted() {
            return Ok(None);
        }
        let callable = object.callable();
        let sentinel = object.sentinel();
        let result = call_value(instance, callable, &[], &[])?;
        // **重入耗尽**（round 200，gh-101892）：`callable` 自己把本迭代器耗尽了（例如它内部
        // `list(iterator)`）——参照的口径是"**本次结果不再交出**，直接 `StopIteration`" ✓；
        // 先前只看"返回值 == 哨兵" ⇒ 重入耗尽后仍把结果交出去 ✗（`test_iter.test_iter_function_
        // concealing_reentrant_exhaustion` 实测 "StopIteration not raised" ✓）。
        if object.exhausted() {
            release(instance, result);
            return Ok(None);
        }
        match crate::executor::values_equal_public(instance, result, sentinel) {
            Ok(true) => {
                release(instance, result);
                object.set_exhausted();
                return Ok(None);
            }
            Ok(false) => {}
            Err(error) => {
                release(instance, result);
                return Err(error);
            }
        }
        return Ok(Some(result));
    }
    // SAFETY: 类型身份已确认是 IteratorObject 的某个类型。
    let object = unsafe { &*iterator.as_ptr().cast::<IteratorObject>() };
    // **字典迭代中改键 ⇒ `RuntimeError`**（`P3-41` round 42；参照口径）——
    // 先前不检测 ⇒ `for i in d: d[i+1] = 1` 的循环**永不结束**（`test_dict.test_mutating_iteration`）。
    // 文案两档照参照：长度变了 ⇒ `changed size`；只变键集 ⇒ `changed keys` ✓。
    // **`items()`／`values()` 的迭代器同样要检测**（round 119）：参照里对 dict 的
    // key／value／item 三种迭代器都报 `RuntimeError: dictionary changed size during iteration` ✓
    //（`test_dict.test_mutating_iteration_delete_over_items`／`..._values` ✓）。
    // 用**缓存指针**比较（这几个类型是**按需建**的：惰性建之前不存在 ✓，缓存按代数重建 ✓）。
    let dict_iterator = instance.hot_type_is(HotId::DictKeyIterator, ty)
        || instance.hot_type_is(HotId::DictValueIterator, ty)
        || instance.hot_type_is(HotId::DictItemIterator, ty);
    if dict_iterator {
        // SAFETY: 类型身份刚确认。
        let dict = unsafe { &*object.target().as_ptr().cast::<crate::builtin_objects::DictObject>() };
        let changed = match object.check_dict_version(instance) {
            Err(()) => true,
            Ok(_) => false,
        };
        if changed {
            let message = if object.guard_len() != dict.len() {
                "dictionary changed size during iteration"
            } else {
                "dictionary keys changed during iteration"
            };
            return Err(instance.raise_builtin_error("RuntimeError", message));
        }
    }
    // **耗尽哨兵**（round 110）：吐过 `StopIteration` 就永久耗尽 ✓（见 `mark_exhausted` 注释）。
    if object.is_exhausted() {
        return Ok(None);
    }
    let target = object.target();
    let index = object.index();
    let dict_iterator = instance.hot_type_is(HotId::DictValueIterator, ty)
        || instance.hot_type_is(HotId::DictItemIterator, ty)
        || instance.hot_type_is(HotId::DictKeyIterator, ty);
    let item = if dict_iterator {
        let dict = unsafe { &*target.as_ptr().cast::<DictObject>() };
        let Some((position, (key, value))) = dict.next_live_entry(index) else {
            object.mark_exhausted();
            return Ok(None);
        };
        object.set_index(position + 1);
        if instance.hot_type_is(HotId::DictValueIterator, ty) {
            instance.retain(value)
        } else if instance.hot_type_is(HotId::DictItemIterator, ty) {
            instance.new_tuple(vec![instance.retain(key), instance.retain(value)])
        } else {
            instance.retain(key)
        }
    } else {
        let length = iterable_length(instance, target, opcode)?;
        if index >= length {
            object.mark_exhausted();
            return Ok(None);
        }
        let item = iterable_item(instance, target, index, opcode)?;
        object.advance();
        item
    };
    Ok(Some(item))
}

/// 调一次 **`__next__` 协议**（`OM-11` 的属性通道）：返回下一个值（新引用）或**原样**的错误。
///
/// 只做"找方法 → 调 → 还方法"；`StopIteration` 怎么处置由**调用方**决定：
/// `for` 循环吞掉（[`advance_iterator_at`]），`next()` **原样抛回**（[`next_value`]，round 294）。
pub(crate) fn call_next_method(
    instance: &Instance,
    iterator: NonNull<Header>,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    let method = match attribute_optional(instance, iterator, "__next__") {
        Ok(Some(method)) => method,
        Ok(None) => {
            // SAFETY: iterator 是存活对象。
            let iterator_type = unsafe { iterator.as_ref() }.ty();
            let name = instance.type_name(iterator_type).to_owned();
            if crate::diag::flag_site!("PYAWA_ITER_DEBUG") {
                eprintln!(
                    "[advance_iterator] 不可迭代：type={name} site={}",
                    instance.current_site()
                );
            }
            // **用户自定义类的迭代器 ⇒ 参照口径的 `TypeError`**（round 135）：`test_iter.test_3720`
            // 的 `BadIterator` 在 `__next__` 里 `del BadIterator.__next__` ⇒ 参照抛
            // `TypeError: 'BadIterator' object is not iterable` 且被测试捕获 ✓；先前落 `Unsupported`
            //（宿主当"未接线"直接 abort）✗ ⇒ `test_iter` 整档被首格截断 ✓。
            // **内建迭代器保持 `Unsupported`**（既有口径）：改成 `TypeError` 会让 `test_itertools`
            // 的 10M 空链用例走异常路径变慢（113 s ⇒ 越过 120 s 线 ⇒ 该套件 ok→timeout ✗，实测过 ✓）。
            if instance.is_user_type_object(iterator_type) {
                // **所有权**：`iterator` 是**借用**（调用方持有那一份）⇒ 这里不能释放
                // （A-4 P3 探针实测 `next(BadIter())` 后堆损坏：这里和 builtin `next` 各放一次）。
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("'{name}' object is not iterable"),
                ));
            }
            return Err(ExecError::Unsupported {
                opcode,
                what: "这个对象既不是内建迭代器，也没有 `__next__`",
            });
        }
        Err(error) => return Err(error),
    };
    let result = call_value(instance, method, &[], &[]);
    release(instance, method);
    result
}

/// `list_reverseiterator` 的推进分支（从 `advance_iterator` 原样搬来）。
pub(crate) fn advance_list_reverseiterator(instance: &Instance, iterator: NonNull<Header>, _opcode: u8) -> Result<Option<NonNull<Header>>, ExecError> {
        // **反向遍历** ✓（第 227 轮）：`index` 存"**下一个要取的下标 ＋ 1**" ✓ ⇒ `0` ＝ 取完 ✓
        //（空表 ⇒ 初值 0 ⇒ 立刻耗尽 ✓，不必另设哨兵 ✓）。
        // SAFETY: 类型身份刚确认。
        let state = unsafe { &*iterator.as_ptr().cast::<IteratorObject>() };
        let index = state.index.get();
        if index == 0 {
            return Ok(None);
        }
        state.index.set(index - 1);
        // SAFETY: target 由本对象持有一份引用，存活。
        let target = state.target;
        let list = unsafe { &*target.as_ptr().cast::<crate::builtin_objects::ListObject>() };
        let value = list.items()[index - 1];
        // SAFETY: value 由列表持有，这里新增一份引用交给调用方。
        unsafe { instance.incref_object(value.as_ptr()) };
        return Ok(Some(value));
}

/// `reversed` 的推进分支（从 `advance_iterator` 原样搬来）。
pub(crate) fn advance_reversed(instance: &Instance, iterator: NonNull<Header>, _opcode: u8) -> Result<Option<NonNull<Header>>, ExecError> {
        // **通用反向迭代** ✓（第 727 轮）：序列协议 `x[index]` ✓；`index` 是"下一个要取的下标 ＋ 1" ✓。
        // SAFETY: 类型身份刚确认。
        let state = unsafe { &*iterator.as_ptr().cast::<IteratorObject>() };
        let index = state.index.get();
        if index == 0 {
            return Ok(None);
        }
        state.index.set(index - 1);
        let target = state.target;
        let key = instance.new_int((index - 1) as i64);
        // **`x[i]` 的同一处实现** ✓（内建序列与 `__getitem__` 都认 ✓）。
        let result = crate::executor::subscript::subscript_read(instance, target, key);
        release(instance, key);
        return result.map(Some);
}

/// `count` 的推进分支（从 `advance_iterator` 原样搬来）。
pub(crate) fn advance_count(instance: &Instance, iterator: NonNull<Header>, opcode: u8) -> Result<Option<NonNull<Header>>, ExecError> {
        // `itertools.count`：先吐当前值，再按步长推进。**只含整数**（不持引用）。
        // 越过 `i64` ⇒ 如实报"未接线"（任意精度的口径还没裁，见契约 §5.2.6）——**不静默回绕**。
        // SAFETY: 类型身份刚确认。
        let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::CountIteratorObject>() };
        let value = state.current();
        if state.bump().is_none() {
            return Err(ExecError::Unsupported {
                opcode,
                what: "itertools.count 的下一个值超出本层 i64 范围（任意精度的口径待裁）",
            });
        }
        return Ok(Some(instance.new_int(value)));
}

/// `repeat` 的推进分支（从 `advance_iterator` 原样搬来）。
pub(crate) fn advance_repeat(instance: &Instance, iterator: NonNull<Header>, opcode: u8) -> Result<Option<NonNull<Header>>, ExecError> {
        // SAFETY: 类型身份刚确认。
        let state = unsafe {
            &*iterator
                .as_ptr()
                .cast::<crate::builtin_objects::ItStateObject>()
        };
        let crate::builtin_objects::ItStateKind::Repeat { value, remaining } = state.kind() else {
            return Err(ExecError::Unsupported {
                opcode,
                what: "repeat 的状态不是 Repeat",
            });
        };
        if remaining == 0 {
            return Ok(None);
        }
        if remaining > 0 {
            state.set_kind(crate::builtin_objects::ItStateKind::Repeat {
                value,
                remaining: remaining - 1,
            });
        }
        // `advance` 的约定：返回**新引用**
        // SAFETY: value 由本迭代器持有，存活。
        unsafe { instance.incref_object(value.as_ptr()) };
        return Ok(Some(value));
}

/// `islice` 的推进分支（从 `advance_iterator` 原样搬来）。
pub(crate) fn advance_islice(instance: &Instance, iterator: NonNull<Header>, opcode: u8, depth: usize) -> Result<Option<NonNull<Header>>, ExecError> {
        // SAFETY: 类型身份刚确认。
        let state = unsafe {
            &*iterator
                .as_ptr()
                .cast::<crate::builtin_objects::ItStateObject>()
        };
        loop {
            let crate::builtin_objects::ItStateKind::Islice {
                inner,
                start,
                position,
                stop,
                step,
            } = state.kind()
            else {
                return Err(ExecError::Unsupported {
                    opcode,
                    what: "islice 的状态不是 Islice",
                });
            };
            // 耗尽点：**实测**是 `max(start, stop)`（`start >= stop` 也照样消费到 `start`）；
            // `stop < 0` ⇒ 无上界
            let bound = if stop < 0 { i64::MAX } else { start.max(stop) };
            if position >= bound {
                return Ok(None);
            }
            // 从内层取一个：内层耗尽也 ⇒ 耗尽（短输入照参照）
            let Some(item) = advance_iterator_at(instance, inner, opcode, depth + 1)? else {
                return Ok(None);
            };
            let position = position + 1;
            let index = position - 1;
            let wanted = index >= start
                && (stop < 0 || index < stop)
                && (index - start) % step == 0;
            state.set_kind(crate::builtin_objects::ItStateKind::Islice {
                inner,
                start,
                position,
                stop,
                step,
            });
            if wanted {
                return Ok(Some(item));
            }
            // 跳过这一个（不在让出序列上）：归还引用后继续
            release(instance, item);
        }
}

