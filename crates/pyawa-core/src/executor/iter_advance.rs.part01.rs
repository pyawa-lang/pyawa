use crate::executor::*;
use crate::HotId;
use crate::header::Header;
use crate::instance::Instance;
use crate::IteratorObject;
use crate::TupleObject;
use core::ptr::NonNull;

/// **A-4 P3／A-3**：`map`／`filter` 链的堆上显式 worklist 推进。
///
/// 语义与 [`advance_map`]／[`advance_filter`]／[`advance_zip`]／[`advance_islice`] 逐项一致
/// （惰性、`StopIteration` 传播、异常原样、引用归属），只是把"外层推进要先推进内层"的递归换成
/// [`ChainTask`] 栈：
/// - 下降：`map`／`zip` 压任务、先推进第 0 个输入；`filter`／`islice` 压任务、推进 inner；
/// - 其余迭代器（range/list/…）仍走 [`advance_iterator_at`]（保留 A-0 的深度守卫）；
/// - 上升：`map` 收齐输入值后调函数、`zip` 收齐后造元组；`filter` 谓词为假就继续推进 inner；
///   `islice` 按 `start/stop/step` 跳过或让出（每消费一项都回写迭代器载荷的 `position`）。
///
/// 链深超过 `recursion_limit` ⇒ 可捕获 `RecursionError`（与 A-0 的"内建迭代器链"口径一致）。
enum ChainTask {
    Map {
        function: NonNull<Header>,
        inputs: Vec<NonNull<Header>>,
        next: usize,
        row: Vec<NonNull<Header>>,
    },
    Filter {
        predicate: NonNull<Header>,
        inner: NonNull<Header>,
    },
    /// **A-4 P3b**：`zip`（多输入；收齐一轮造 tuple，任一输入耗尽即收摊）。
    Zip {
        inputs: Vec<NonNull<Header>>,
        next: usize,
        row: Vec<NonNull<Header>>,
    },
    /// **A-4 P3b**：`islice`（`start/stop/step`；每消费一项回写载荷 `position`）。
    Islice {
        iterator: NonNull<Header>,
        inner: NonNull<Header>,
        start: i64,
        position: i64,
        stop: i64,
        step: i64,
    },
    /// **A-4 P3b2a**：`zip_longest`（多输入＋fillvalue；全空才收摊）。
    ZipLongest {
        inputs: Vec<NonNull<Header>>,
        next: usize,
        row: Vec<Option<NonNull<Header>>>,
        fill: NonNull<Header>,
    },
    /// **A-4 P3b2a**：`chain`（`waiting` ⇒ 正在向外层要下一个可迭代对象）。
    Chain {
        iterator: NonNull<Header>,
        outer: NonNull<Header>,
        inner: Option<NonNull<Header>>,
        waiting: bool,
    },
    /// **A-4 P3b2a**：`pairwise`（保留上一项，产出 2-tuple）。
    Pairwise {
        iterator: NonNull<Header>,
        inner: NonNull<Header>,
        previous: Option<NonNull<Header>>,
    },
    /// **A-4 P3b2a**：`batched`（每 `size` 个一行，尾部可短）。
    Batched {
        iterator: NonNull<Header>,
        inner: NonNull<Header>,
        size: usize,
        batch: Vec<NonNull<Header>>,
    },
    /// **A-4 P3b2a**：`cycle`（`filling` 时推进 inner 并缓存）。
    Cycle {
        iterator: NonNull<Header>,
        inner: NonNull<Header>,
        filling: bool,
        index: i64,
    },
}

fn advance_chain_worklist(
    instance: &Instance,
    root: NonNull<Header>,
    opcode: u8,
    depth: usize,
) -> Result<Option<NonNull<Header>>, ExecError> {
    let none = instance.singletons().none();
    let mut tasks: Vec<ChainTask> = Vec::new();
    let mut current = root;
    let mut value: Option<NonNull<Header>> = None;
    loop {
        if depth + tasks.len() > instance.recursion_limit() {
            // 先归还 worklist 里可能攒下的行值（错误路径不泄漏）。
            for task in tasks.drain(..) {
                match task {
                    ChainTask::Map { row, .. } | ChainTask::Zip { row, .. } => {
                        for item in row {
                            release(instance, item);
                        }
                    }
                    ChainTask::ZipLongest { row, .. } => {
                        for item in row.into_iter().flatten() {
                            release(instance, item);
                        }
                    }
                    ChainTask::Batched { batch, .. } => {
                        for item in batch {
                            release(instance, item);
                        }
                    }
                    ChainTask::Filter { .. }
                    | ChainTask::Islice { .. }
                    | ChainTask::Chain { .. }
                    | ChainTask::Pairwise { .. }
                    | ChainTask::Cycle { .. } => {}
                }
            }
            return Err(crate::executor::native_recursion_error(instance));
        }
        if value.is_none() {
            // SAFETY: current 是链上存活对象。
            let ty = unsafe { current.as_ref() }.ty();
            if instance.hot_type_is(HotId::Map, ty) {
                // SAFETY: 类型刚确认 ⇒ `ItStateObject` 载荷。
                let state = unsafe {
                    &*current.as_ptr().cast::<crate::builtin_objects::ItStateObject>()
                };
                let crate::builtin_objects::ItStateKind::Map { function, iterators } = state.kind()
                else {
                    return Err(ExecError::Unsupported {
                        opcode,
                        what: "map 的状态不对",
                    });
                };
                // SAFETY: iterators 是本迭代器持有的 list，链根存活期间有效。
                let list = unsafe { &*iterators.as_ptr().cast::<crate::ListObject>() };
                if list.is_empty() {
                    return Ok(None);
                }
                let mut inputs = Vec::with_capacity(list.len());
                for index in 0..list.len() {
                    inputs.push(list.item(index).expect("下标在范围内"));
                }
                current = inputs[0];
                tasks.push(ChainTask::Map {
                    function,
                    inputs,
                    next: 1,
                    row: Vec::new(),
                });
                continue;
            }
            if instance.hot_type_is(HotId::Filter, ty) {
                // SAFETY: 类型刚确认。
                let state = unsafe {
                    &*current.as_ptr().cast::<crate::builtin_objects::ItStateObject>()
                };
                let crate::builtin_objects::ItStateKind::Filter { predicate, inner } = state.kind()
                else {
                    return Err(ExecError::Unsupported {
                        opcode,
                        what: "filter 的状态不对",
                    });
                };
                current = inner;
                tasks.push(ChainTask::Filter { predicate, inner });
                continue;
            }
            if instance.hot_type_is(HotId::Zip, ty) {
                // SAFETY: 类型刚确认。
                let state = unsafe {
                    &*current.as_ptr().cast::<crate::builtin_objects::ItStateObject>()
                };
                let crate::builtin_objects::ItStateKind::Zip { iterators } = state.kind() else {
                    return Err(ExecError::Unsupported {
                        opcode,
                        what: "zip 的状态不对",
                    });
                };
                // SAFETY: iterators 是本迭代器持有的 list，链根存活期间有效。
                let list = unsafe { &*iterators.as_ptr().cast::<crate::ListObject>() };
                if list.is_empty() {
                    return Ok(None);
                }
                let mut inputs = Vec::with_capacity(list.len());
                for index in 0..list.len() {
                    inputs.push(list.item(index).expect("下标在范围内"));
                }
                current = inputs[0];
                tasks.push(ChainTask::Zip {
                    inputs,
                    next: 1,
                    row: Vec::new(),
                });
                continue;
            }
            if instance.hot_type_is(HotId::Islice, ty) {
                // SAFETY: 类型刚确认。
                let state = unsafe {
                    &*current.as_ptr().cast::<crate::builtin_objects::ItStateObject>()
                };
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
                // 与 `advance_islice` 同口径：耗尽点＝max(start, stop)（stop<0 ⇒ 无上界）。
                let bound = if stop < 0 { i64::MAX } else { start.max(stop) };
                if position >= bound {
                    return Ok(None);
                }
                let islice_object = current;
                current = inner;
                tasks.push(ChainTask::Islice {
                    iterator: islice_object,
                    inner,
                    start,
                    position,
                    stop,
                    step,
                });
                continue;
            }
            if instance.hot_type_is(HotId::ZipLongest, ty) {
                // SAFETY: 类型刚确认。
                let state = unsafe { &*current.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
                let crate::builtin_objects::ItStateKind::ZipLongest { iterators, fillvalue } = state.kind() else {
                    return Err(ExecError::Unsupported { opcode, what: "zip_longest 状态不对" });
                };
                // SAFETY: iterators 由本迭代器持有。
                let list = unsafe { &*iterators.as_ptr().cast::<crate::ListObject>() };
                if list.is_empty() { return Ok(None); }
                let mut inputs = Vec::with_capacity(list.len());
                for index in 0..list.len() { inputs.push(list.item(index).expect("范围内")); }
                current = inputs[0];
                tasks.push(ChainTask::ZipLongest { inputs, next: 1, row: Vec::new(), fill: fillvalue });
                continue;
            }
            if instance.hot_type_is(HotId::Chain, ty) {
                let state = unsafe { &*current.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
                let crate::builtin_objects::ItStateKind::Chain { outer, current: inner } = state.kind() else {
                    return Err(ExecError::Unsupported { opcode, what: "chain 状态不对" });
                };
                let iterator = current;
                match inner {
                    Some(inner) => {
                        current = inner;
                        tasks.push(ChainTask::Chain { iterator, outer, inner: Some(inner), waiting: false });
                    }
                    None => {
                        current = outer;
                        tasks.push(ChainTask::Chain { iterator, outer, inner: None, waiting: true });
                    }
                }
                continue;
            }
            if instance.hot_type_is(HotId::Pairwise, ty) {
                let state = unsafe { &*current.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
                let crate::builtin_objects::ItStateKind::Pairwise { inner, previous } = state.kind() else {
                    return Err(ExecError::Unsupported { opcode, what: "pairwise 状态不对" });
                };
                let iterator = current;
                current = inner;
                tasks.push(ChainTask::Pairwise { iterator, inner, previous });
                continue;
            }
            if instance.hot_type_is(HotId::Batched, ty) {
                let state = unsafe { &*current.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
                let crate::builtin_objects::ItStateKind::Batched { inner, size, done } = state.kind() else {
                    return Err(ExecError::Unsupported { opcode, what: "batched 状态不对" });
                };
                if done { return Ok(None); }
                let iterator = current;
                current = inner;
                tasks.push(ChainTask::Batched { iterator, inner, size: size as usize, batch: Vec::new() });
                continue;
            }
            if instance.hot_type_is(HotId::Cycle, ty) {
                let state = unsafe { &*current.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
                let crate::builtin_objects::ItStateKind::Cycle { inner, cache, filling, index } = state.kind() else {
                    return Err(ExecError::Unsupported { opcode, what: "cycle 状态不对" });
                };
                if filling {
                    let iterator = current;
                    current = inner;
                    tasks.push(ChainTask::Cycle { iterator, inner, filling: true, index });
                    continue;
                }
                // SAFETY: cache 由本迭代器持有。
                let list = unsafe { &*cache.as_ptr().cast::<crate::ListObject>() };
                if list.is_empty() { return Ok(None); }
                let length = list.len() as i64;
                let item = list.item(index as usize).expect("游标在范围内");
                // SAFETY: item 由缓存持有。
                unsafe { instance.incref_object(item.as_ptr()) };
                state.set_kind(crate::builtin_objects::ItStateKind::Cycle {
                    inner, cache, filling: false, index: (index + 1) % length,
                });
                value = Some(item);
                continue;
            }
            // 链底：非链式迭代器仍走既有推进（含 A-0 深度守卫）。
            value = advance_iterator_at(instance, current, opcode, depth + tasks.len() + 1)?;
        }
        let Some(task) = tasks.pop() else {
            return Ok(value);
        };
        match task {
            ChainTask::Map {
                function,
                inputs,
                next,
                mut row,
            } => {
                let Some(item) = value.take() else {
                    // 输入耗尽 ⇒ 整条 map 耗尽；已收到的行值归还。
                    for item in row {
                        release(instance, item);
                    }
                    return Ok(None);
                };
                row.push(item);
                if next < inputs.len() {
                    current = inputs[next];
                    tasks.push(ChainTask::Map {
                        function,
                        inputs,
                        next: next + 1,
                        row,
                    });
                    continue;
                }
                let outcome = call_value(instance, function, &row, &[]);
                for item in row {
                    release(instance, item);
                }
                value = Some(outcome?);
            }
            ChainTask::Filter { predicate, inner } => {
                let Some(item) = value.take() else {
                    return Ok(None);
                };
                let truthy = if predicate == none {
                    match truthiness(instance, item, opcode) {
                        Ok(value) => value,
                        Err(error) => {
                            release(instance, item);
                            return Err(error);
                        }
                    }
                } else {
                    let verdict = match call_value(instance, predicate, &[item], &[]) {
                        Ok(value) => value,
                        Err(error) => {
                            release(instance, item);
                            return Err(error);
                        }
                    };
                    let truthy = match truthiness(instance, verdict, opcode) {
                        Ok(value) => value,
                        Err(error) => {
                            release(instance, verdict);
                            release(instance, item);
                            return Err(error);
                        }
                    };
                    release(instance, verdict);
                    truthy
                };
                if truthy {
                    value = Some(item);
                } else {
                    release(instance, item);
                    // **谓词为假 ⇒ 同一层 filter 要重新挂回 worklist**再推进 inner；
                    // 先前把任务弹掉后直接下降 ⇒ 该层过滤条件丢失（`filter(bool, …)` 实测）。
                    tasks.push(ChainTask::Filter { predicate, inner });
                    current = inner;
                    value = None;
                }
            }
            ChainTask::Zip {
                inputs,
                next,
                mut row,
            } => {
                let Some(item) = value.take() else {
                    // 任一输入耗尽 ⇒ 整条 zip 收摊；已收到的行值归还。
                    for item in row {
                        release(instance, item);
                    }
                    return Ok(None);
                };
                row.push(item);
                if next < inputs.len() {
                    current = inputs[next];
                    tasks.push(ChainTask::Zip {
                        inputs,
                        next: next + 1,
                        row,
                    });
                    continue;
                }
                // `new_tuple` 吃掉每个元素那份引用（新引用）⇒ 直接交出去。
                value = Some(instance.new_tuple(row));
            }
            ChainTask::Islice {
                iterator,
                inner,
                start,
                mut position,
                stop,
                step,
            } => {
                let Some(item) = value.take() else {
                    return Ok(None);
                };
                position += 1;
                let index = position - 1;
                let wanted = index >= start
                    && (stop < 0 || index < stop)
                    && (index - start) % step == 0;
                // 每消费一项都回写载荷（与 `advance_islice` 同口径：惰性位置在迭代器上）。
                // SAFETY: iterator 是本链上的存活 islice 对象。
                let state =
                    unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
                state.set_kind(crate::builtin_objects::ItStateKind::Islice {
                    inner,
                    start,
                    position,
                    stop,
                    step,
                });
                if wanted {
                    value = Some(item);
                } else {
                    release(instance, item);
                    // **耗尽点要在这里复查**：`start >= stop` 时 `position` 到 `max(start, stop)`
                    // 就应停止（参照"仍消费 start 个"）——先前无条件下降 inner ⇒ 越过边界后
                    // 无限消费（`islice(count(100), 5, 2)` 实测挂死；release 构建暴露）。
                    let bound = if stop < 0 { i64::MAX } else { start.max(stop) };
                    if position >= bound {
                        return Ok(None);
                    }
                    tasks.push(ChainTask::Islice {
                        iterator,
                        inner,
                        start,
                        position,
                        stop,
                        step,
                    });
                    current = inner;
                    value = None;
                }
            }
            ChainTask::ZipLongest { inputs, next, mut row, fill } => {
                row.push(value.take());
                if next < inputs.len() {
                    current = inputs[next];
                    tasks.push(ChainTask::ZipLongest { inputs, next: next + 1, row, fill });
                    continue;
                }
                if row.iter().all(Option::is_none) {
                    return Ok(None);
                }
                let mut items = Vec::with_capacity(row.len());
                for item in row {
                    match item {
                        Some(item) => items.push(item),
                        None => {
                            // SAFETY: fill 由迭代器持有。
                            unsafe { instance.incref_object(fill.as_ptr()) };
                            items.push(fill);
                        }
                    }
                }
                value = Some(instance.new_tuple(items));
            }
            ChainTask::Chain { iterator, outer, inner, waiting } => {
                if waiting {
                    let Some(next_iterable) = value.take() else { return Ok(None) };
                    let inner = match iter_value(instance, next_iterable) {
                        Ok(inner) => inner,
                        Err(error) => { release(instance, next_iterable); return Err(error); }
                    };
                    release(instance, next_iterable);
                    // SAFETY: iterator 是本链上的存活 chain 对象。
                    let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
                    state.set_kind(crate::builtin_objects::ItStateKind::Chain { outer, current: Some(inner) });
                    tasks.push(ChainTask::Chain { iterator, outer, inner: Some(inner), waiting: false });
                    current = inner;
                    continue;
                }
                match value.take() {
                    Some(item) => value = Some(item),
                    None => {
                        let inner = inner.expect("非 waiting 的 chain 任务必有 inner");
                        release(instance, inner);
                        // SAFETY: iterator 是本链上的存活 chain 对象。
                        let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
                        state.set_kind(crate::builtin_objects::ItStateKind::Chain { outer, current: None });
                        tasks.push(ChainTask::Chain { iterator, outer, inner: None, waiting: true });
                        current = outer;
                        continue;
                    }
                }
            }
            ChainTask::Pairwise { iterator, inner, previous } => {
                let Some(item) = value.take() else { return Ok(None) };
                match previous {
                    Some(last) => {
                        // SAFETY: 两者存活。
                        unsafe { instance.incref_object(last.as_ptr()); instance.incref_object(item.as_ptr()); }
                        let pair = instance.new_tuple(vec![last, item]);
                        // SAFETY: iterator 是本链上的存活 pairwise 对象。
                        let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
                        state.set_kind(crate::builtin_objects::ItStateKind::Pairwise { inner, previous: Some(item) });
                        release(instance, last);
                        value = Some(pair);
                    }
                    None => {
                        // SAFETY: iterator 是本链上的存活 pairwise 对象。
                        let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
                        state.set_kind(crate::builtin_objects::ItStateKind::Pairwise { inner, previous: Some(item) });
                        tasks.push(ChainTask::Pairwise { iterator, inner, previous: Some(item) });
                        current = inner;
                        continue;
                    }
                }
            }
            ChainTask::Batched { iterator, inner, size, mut batch } => {
                match value.take() {
                    Some(item) => {
                        batch.push(item);
                        if batch.len() >= size {
                            value = Some(instance.new_tuple(batch));
                        } else {
                        tasks.push(ChainTask::Batched { iterator, inner, size, batch });
                        current = inner;
                        continue;
                        }
                    }
                    None => {
                        // SAFETY: iterator 是本链上的存活 batched 对象。
                        let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
                        state.set_kind(crate::builtin_objects::ItStateKind::Batched { inner, size: size as i64, done: true });
                        if batch.is_empty() { return Ok(None); }
                        value = Some(instance.new_tuple(batch));
                    }
                }
            }
            ChainTask::Cycle { iterator, inner, filling, index } => {
                if filling {
                    if let Some(item) = value.take() {
                        // SAFETY: item 存活；cache 由迭代器持有。
                        unsafe {
                            instance.incref_object(item.as_ptr());
                            let state = &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>();
                            let crate::builtin_objects::ItStateKind::Cycle { cache, .. } = state.kind() else { unreachable!() };
                            (&*cache.as_ptr().cast::<crate::ListObject>()).append(item);
                        }
                        value = Some(item);
                    } else {
                        // SAFETY: iterator 是本链上的存活 cycle 对象。
                        let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
                        let crate::builtin_objects::ItStateKind::Cycle { cache, .. } = state.kind() else { unreachable!() };
                        state.set_kind(crate::builtin_objects::ItStateKind::Cycle { inner, cache, filling: false, index: 0 });
                        // SAFETY: cache 由本迭代器持有。
                        let list = unsafe { &*cache.as_ptr().cast::<crate::ListObject>() };
                        if list.is_empty() { return Ok(None); }
                        let length = list.len() as i64;
                        let item = list.item(0).expect("cache 非空");
                        unsafe { instance.incref_object(item.as_ptr()) };
                        state.set_kind(crate::builtin_objects::ItStateKind::Cycle { inner, cache, filling: false, index: 1 % length });
                        value = Some(item);
                    }
                } else {
                    // 重放态任务（理论上不会 push 这种任务；安全兜底）。
                    // SAFETY: iterator 是本链上的存活 cycle 对象。
                    let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
                    let crate::builtin_objects::ItStateKind::Cycle { cache, .. } = state.kind() else { unreachable!() };
                    let list = unsafe { &*cache.as_ptr().cast::<crate::ListObject>() };
                    if list.is_empty() { return Ok(None); }
                    let length = list.len() as i64;
                    let item = list.item(index as usize).expect("游标");
                    unsafe { instance.incref_object(item.as_ptr()) };
                    state.set_kind(crate::builtin_objects::ItStateKind::Cycle { inner, cache, filling: false, index: (index + 1) % length });
                    value = Some(item);
                }
            }
        }
    }
}


/// **A-4 P3b2b-1b**：FilterLike 链是否至少一层谓词是脚本（走 FOR_ITER 挂起）。
pub(crate) fn filterlike_has_script(instance: &Instance, object: NonNull<Header>, depth: usize) -> bool {
    if depth > instance.recursion_limit() {
        return false;
    }
    let ty = instance.type_of(object);
    if instance.hot_type_is(HotId::Starmap, ty) {
        // SAFETY: 类型刚确认。
        let state = unsafe { &*object.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
        let crate::builtin_objects::ItStateKind::Starmap { inner, function } = state.kind() else {
            return false;
        };
        if instance.type_name(instance.type_of(function)) == "function" {
            return true;
        }
        return filterlike_has_script(instance, inner, depth + 1);
    }
    for id in [HotId::Takewhile, HotId::Dropwhile, HotId::Filterfalse] {
        if instance.hot_type_is(id, ty) {
            // SAFETY: 类型刚确认。
            let state = unsafe { &*object.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
            let crate::builtin_objects::ItStateKind::FilterLike { inner, predicate, .. } = state.kind() else {
                return false;
            };
            if instance.type_name(instance.type_of(predicate)) == "function" {
                return true;
            }
            return filterlike_has_script(instance, inner, depth + 1);
        }
    }
    false
}

/// **A-4 P3b2b-1b**：`FOR_ITER` 的 FilterLike 挂起推进。
///
/// 首次建 `ChainPlan`；重放时消费 `memo` 的谓词 bool；`NeedPredicate` 存 plan、arm 续点并
/// 调 predicate 脚本（`SuspendScriptCall`）；`Item`/`Exhausted` 清 plan 并返回。
pub(crate) fn advance_filterlike_for_iter(
    instance: &Instance,
    iterator: NonNull<Header>,
    opcode: u8,
) -> Result<Option<NonNull<Header>>, ExecError> {
    let Some(caller) = instance.current_frame() else {
        return Err(ExecError::Unsupported { opcode, what: "FOR_ITER ChainPlan 缺少当前帧" });
    };
    // SAFETY: caller 正在执行本 FOR_ITER。
    let caller = unsafe { &*caller.as_ptr().cast::<crate::frame::Frame>() };
    let ip = caller.instruction_pointer();
    let resumed = caller.take_chain_plan();
    let (mut plan, mut decision) = match resumed {
        Some(plan) => {
            let Some(value) = caller.suspension_memo_hit(instance) else {
                caller.clear_chain_plan(instance);
                caller.finish_suspension(instance);
                return Err(ExecError::Unsupported { opcode, what: "FOR_ITER ChainPlan 缺谓词结果" });
            };
            let decision = match plan.awaiting_kind() {
                Some(crate::builtin_objects::chain_plan::ChainKind::Filter { .. }) => {
                    match instance.truthiness_of(value) {
                        Ok(v) => {
                            unsafe { instance.release_object(value.as_ptr()) };
                            crate::builtin_objects::chain_plan::ChainDecision::Predicate(v)
                        }
                        Err(error) => {
                            unsafe { instance.release_object(value.as_ptr()) };
                            caller.finish_suspension(instance);
                            return Err(error);
                        }
                    }
                }
                Some(crate::builtin_objects::chain_plan::ChainKind::StarMap)
                | Some(crate::builtin_objects::chain_plan::ChainKind::Accumulate { .. }) => {
                    crate::builtin_objects::chain_plan::ChainDecision::Callback(value)
                }
                None => {
                    unsafe { instance.release_object(value.as_ptr()) };
                    caller.finish_suspension(instance);
                    return Err(ExecError::Unsupported { opcode, what: "ChainPlan 无 awaiting" });
                }
            };
            (plan, Some(decision))
        }
        None => (
            crate::builtin_objects::chain_plan::ChainPlan::new(instance, iterator)?,
            None,
        ),
    };
    loop {
        let step = match plan.step(instance, decision) {
            Ok(step) => step,
            Err(error) => {
                plan.release(instance);
                caller.clear_chain_plan(instance);
                caller.finish_suspension(instance);
                return Err(error);
            }
        };
        match step {
            crate::builtin_objects::chain_plan::ChainStep::NeedCall { level, args } => {
                let Some(callable) = plan.callable(level) else {
                    return Err(ExecError::Unsupported { opcode: 0, what: "ChainCall 缺 callable" });
                };
                let is_filter = matches!(plan.kind_at(level), crate::builtin_objects::chain_plan::ChainKind::Filter { .. });
                if !caller.suspension_matches(opcode, ip) {
                    caller.begin_suspension(opcode, ip, 0);
                }
                caller.set_chain_plan(plan);
                caller.arm_suspension(true);
                match crate::executor::call::call_callable(
                    instance,
                    callable,
                    None,
                    args,
                    Vec::new(),
                    opcode,
                ) {
                    Err(ExecError::SuspendScriptCall { frame }) => {
                        return Err(ExecError::SuspendScriptCall { frame });
                    }
                    Err(error) => {
                        caller.clear_chain_plan(instance);
                        caller.finish_suspension(instance);
                        return Err(error);
                    }
                    Ok(value) => {
                        let next_decision = if is_filter {
                                match instance.truthiness_of(value) {
                                    Ok(truthy) => {
                                        unsafe { instance.release_object(value.as_ptr()) };
                                        crate::builtin_objects::chain_plan::ChainDecision::Predicate(truthy)
                                    }
                                    Err(error) => {
                                        unsafe { instance.release_object(value.as_ptr()) };
                                        caller.clear_chain_plan(instance);
                                        caller.finish_suspension(instance);
                                        return Err(error);
                                    }
                                }
                        } else {
                            crate::builtin_objects::chain_plan::ChainDecision::Callback(value)
                        };
                        plan = caller.take_chain_plan().expect("刚存过");
                        decision = Some(next_decision);
                    }
                }
            }
            crate::builtin_objects::chain_plan::ChainStep::Item(item) => {
                plan.release(instance);
                caller.clear_chain_plan(instance);
                caller.finish_suspension(instance);
                return Ok(Some(item));
            }
            crate::builtin_objects::chain_plan::ChainStep::Exhausted => {
                plan.release(instance);
                caller.clear_chain_plan(instance);
                caller.finish_suspension(instance);
                return Ok(None);
            }
        }
    }
}

