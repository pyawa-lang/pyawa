//! **迭代器推进** —— 从 `format.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! 为什么单独成文件：`advance_iterator` 是**迭代器协议**的推进（内建迭代器 ＋ `__next__` 通道 ＋
//! itertools 状态机），与 `format` 族无关；先前它随 format 族一起落在 `format.rs` ⇒ 文件职责错位
//! （`format.rs` 1358 行里 1024 行是它）。调用方仍走 `crate::executor::advance_iterator`
//! （父模块 `pub(crate) use` 再导出）✓。
//!
//! **round 294 追加**（独立旧 bug 修，不是上面的"原样搬来"口径）：`next()` 内建改用
//! [`next_value`] —— 耗尽时把 `__next__` 抛的 `StopIteration` **原样**抛回（生成器 `return x`
//! 的 `.value` 就是 `x`），而 `for` 循环仍走 [`advance_iterator`]（不需要结束值，行为不变）。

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

/// **专用推进分支链**（round 145 提取）：只有"有专用分支"的迭代器类型才走这里 ✓
/// （调用方先用 [`Instance::is_dedicated_iterator_type`] 一次哈希查过滤 ✓ —— 普通
/// `list_iterator`／`range_iterator` 不再逐个比 20+ 内建名 ✗）。
fn advance_dedicated(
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

fn drive_next_filterlike(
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
fn call_next_method(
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
fn advance_list_reverseiterator(instance: &Instance, iterator: NonNull<Header>, _opcode: u8) -> Result<Option<NonNull<Header>>, ExecError> {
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
fn advance_reversed(instance: &Instance, iterator: NonNull<Header>, _opcode: u8) -> Result<Option<NonNull<Header>>, ExecError> {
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
fn advance_count(instance: &Instance, iterator: NonNull<Header>, opcode: u8) -> Result<Option<NonNull<Header>>, ExecError> {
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
fn advance_repeat(instance: &Instance, iterator: NonNull<Header>, opcode: u8) -> Result<Option<NonNull<Header>>, ExecError> {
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

/// `product` 的推进分支（从 `advance_iterator` 原样搬来）。
fn advance_product(instance: &Instance, iterator: NonNull<Header>, opcode: u8) -> Result<Option<NonNull<Header>>, ExecError> {
        // SAFETY: 类型身份刚确认。
        let state = unsafe {
            &*iterator
                .as_ptr()
                .cast::<crate::builtin_objects::ItStateObject>()
        };
        let crate::builtin_objects::ItStateKind::Product {
            pools,
            indices,
            started,
            done,
        } = state.kind()
        else {
            return Err(ExecError::Unsupported {
                opcode,
                what: "product 的状态不对",
            });
        };
        if done {
            return Ok(None);
        }
        // SAFETY: pools 与 indices 都是本迭代器持有的 list。
        let pool_list = unsafe { &*pools.as_ptr().cast::<crate::ListObject>() };
        let count = pool_list.len();
        let current: Vec<i64> = {
            // SAFETY: indices 是本迭代器持有的 list。
            let cursor = unsafe { &*indices.as_ptr().cast::<crate::ListObject>() };
            (0..cursor.len())
                .map(|index| {
                    cursor
                        .item(index)
                        .and_then(|value| instance.int_value(value))
                        .unwrap_or(0)
                })
                .collect()
        };
        // 各池的长度
        let mut lengths: Vec<i64> = Vec::with_capacity(count);
        for position in 0..count {
            let pool = pool_list.item(position).expect("下标在范围内");
            // SAFETY: 池是本迭代器持有的 list。
            lengths.push(unsafe { &*pool.as_ptr().cast::<crate::ListObject>() }.len() as i64);
        }
        let positions: Option<Vec<i64>> = if !started {
            // **无输入** ⇒ 产出**一个空元组**（实测 `product()` ⇒ `[()]`）；
            // 任一池为空 ⇒ 直接穷尽（实测 `product([1], [])` ⇒ `[]`）
            if lengths.iter().any(|length| *length == 0) {
                None
            } else {
                Some(vec![0; count])
            }
        } else {
            // odometer：从右往左进位
            let mut next = current.clone();
            let mut position = next.len();
            let mut advanced = false;
            while position > 0 {
                position -= 1;
                let limit = lengths.get(position).copied().unwrap_or(0);
                next[position] += 1;
                if next[position] < limit {
                    advanced = true;
                    break;
                }
                next[position] = 0;
            }
            if advanced {
                Some(next)
            } else {
                None
            }
        };
        let Some(positions) = positions else {
            state.set_kind(crate::builtin_objects::ItStateKind::Product {
                pools,
                indices,
                started: true,
                done: true,
            });
            return Ok(None);
        };
        let mut stored: Vec<NonNull<Header>> = Vec::with_capacity(positions.len());
        for position in &positions {
            stored.push(instance.new_int(*position));
        }
        let fresh = instance.new_list(stored);
        release(instance, indices);
        state.set_kind(crate::builtin_objects::ItStateKind::Product {
            pools,
            indices: fresh,
            started: true,
            done: false,
        });
        // 逐池按下标取值（元组接手新引用）
        let mut items: Vec<NonNull<Header>> = Vec::with_capacity(positions.len());
        for (slot, position) in positions.iter().enumerate() {
            let pool = pool_list.item(slot).expect("下标在范围内");
            // SAFETY: 池是本迭代器持有的 list。
            let pool = unsafe { &*pool.as_ptr().cast::<crate::ListObject>() };
            let value = pool.item(*position as usize).expect("下标由算法保证在范围内");
            // SAFETY: 值由池持有，元组要自己那份。
            unsafe { instance.incref_object(value.as_ptr()) };
            items.push(value);
        }
        return Ok(Some(instance.new_tuple(items)));
}

/// `permutations` 的推进分支（从 `advance_iterator` 原样搬来）。
fn advance_permutations(instance: &Instance, iterator: NonNull<Header>, opcode: u8) -> Result<Option<NonNull<Header>>, ExecError> {
        // SAFETY: 类型身份刚确认。
        let state = unsafe {
            &*iterator
                .as_ptr()
                .cast::<crate::builtin_objects::ItStateObject>()
        };
        let crate::builtin_objects::ItStateKind::Permutations {
            pool,
            r,
            indices,
            started,
            done,
        } = state.kind()
        else {
            return Err(ExecError::Unsupported {
                opcode,
                what: "permutations 的状态不对",
            });
        };
        if done {
            return Ok(None);
        }
        // SAFETY: pool 与 indices 都是本迭代器持有的 list。
        let pool_list = unsafe { &*pool.as_ptr().cast::<crate::ListObject>() };
        let n = pool_list.len() as i64;
        let positions: Vec<i64> = if !started {
            // `r > n` ⇒ 直接穷尽（实测）；`r = 0` ⇒ 产出**一个空元组**（实测）
            if r > n {
                state.set_kind(crate::builtin_objects::ItStateKind::Permutations {
                    pool,
                    r,
                    indices,
                    started: true,
                    done: true,
                });
                return Ok(None);
            }
            (0..r).collect()
        } else {
            // SAFETY: indices 是本迭代器持有的 list。
            let current = unsafe { &*indices.as_ptr().cast::<crate::ListObject>() };
            let mut next: Vec<i64> = (0..current.len())
                .map(|index| {
                    current
                        .item(index)
                        .and_then(|value| instance.int_value(value))
                        .unwrap_or(0)
                })
                .collect();
            // 字典序的下一个"互不相同下标"元组（实测顺序正是它）：
            // 从右往左找第一个还能**变大**的位置，把它换成本位之后最小的**未用**值，
            // 再把它右边各位依次填成最小的未用值（递增）
            let mut advanced = false;
            let mut position = next.len();
            while position > 0 {
                position -= 1;
                let used: Vec<i64> = next[..position].to_vec();
                let mut candidate = next[position] + 1;
                while candidate < n && used.contains(&candidate) {
                    candidate += 1;
                }
                if candidate < n {
                    next[position] = candidate;
                    // 右边依次填最小的未用值
                    for follow in (position + 1)..next.len() {
                        let mut fill = 0;
                        while used.contains(&fill) || next[position..follow].contains(&fill) {
                            fill += 1;
                        }
                        next[follow] = fill;
                    }
                    advanced = true;
                    break;
                }
            }
            if !advanced {
                state.set_kind(crate::builtin_objects::ItStateKind::Permutations {
                    pool,
                    r,
                    indices,
                    started: true,
                    done: true,
                });
                return Ok(None);
            }
            next
        };
        let mut stored: Vec<NonNull<Header>> = Vec::with_capacity(positions.len());
        for position in &positions {
            stored.push(instance.new_int(*position));
        }
        let fresh = instance.new_list(stored);
        release(instance, indices);
        state.set_kind(crate::builtin_objects::ItStateKind::Permutations {
            pool,
            r,
            indices: fresh,
            started: true,
            done: false,
        });
        let mut items: Vec<NonNull<Header>> = Vec::with_capacity(positions.len());
        for position in &positions {
            let value = pool_list
                .item(*position as usize)
                .expect("下标由算法保证在范围内");
            // SAFETY: 值由池持有，元组要自己那份。
            unsafe { instance.incref_object(value.as_ptr()) };
            items.push(value);
        }
        return Ok(Some(instance.new_tuple(items)));
}

/// `compress` 的推进分支（从 `advance_iterator` 原样搬来）。
fn advance_compress(instance: &Instance, iterator: NonNull<Header>, opcode: u8, depth: usize) -> Result<Option<NonNull<Header>>, ExecError> {
        // SAFETY: 类型身份刚确认。
        let state = unsafe {
            &*iterator
                .as_ptr()
                .cast::<crate::builtin_objects::ItStateObject>()
        };
        let crate::builtin_objects::ItStateKind::Compress { data, selectors } = state.kind()
        else {
            return Err(ExecError::Unsupported {
                opcode,
                what: "compress 的状态不对",
            });
        };
        loop {
            // 选择器或数据任一先尽 ⇒ 结束（实测短选择器就停）
            let Some(selector) = advance_iterator_at(instance, selectors, opcode, depth + 1)? else {
                return Ok(None);
            };
            let Some(item) = advance_iterator_at(instance, data, opcode, depth + 1)? else {
                release(instance, selector);
                return Ok(None);
            };
            let keep = match truthiness(instance, selector, opcode) {
                Ok(value) => value,
                Err(error) => {
                    release(instance, selector);
                    release(instance, item);
                    return Err(error);
                }
            };
            release(instance, selector);
            if keep {
                return Ok(Some(item));
            }
            release(instance, item);
        }
}

/// `combinations` 的推进分支（从 `advance_iterator` 原样搬来）。
fn advance_combinations(instance: &Instance, iterator: NonNull<Header>, opcode: u8) -> Result<Option<NonNull<Header>>, ExecError> {
        // SAFETY: 类型身份刚确认。
        let state = unsafe {
            &*iterator
                .as_ptr()
                .cast::<crate::builtin_objects::ItStateObject>()
        };
        let crate::builtin_objects::ItStateKind::Combinations {
            pool,
            r,
            indices,
            started,
            done,
            replace,
        } = state.kind()
        else {
            return Err(ExecError::Unsupported {
                opcode,
                what: "combinations 的状态不对",
            });
        };
        if done {
            return Ok(None);
        }
        // SAFETY: pool 与 indices 都是本迭代器持有的 list。
        let pool_list = unsafe { &*pool.as_ptr().cast::<crate::ListObject>() };
        let n = pool_list.len() as i64;
        // `r` 为 0 ⇒ 产出**一个空元组**（实测 `combinations([1,2,3], 0)` ⇒ `[()]`）；
        // `r > n` ⇒ 直接穷尽（实测 `combinations([1,2,3], 4)` ⇒ `[]`）
        let positions: Vec<i64> = if !started {
            // `r > n` 在**可重复**那一支是合法的（实测 `cwr([1,2], 3)` 有 4 个）
            if r > n && !replace {
                state.set_kind(crate::builtin_objects::ItStateKind::Combinations {
                    pool,
                    r,
                    indices,
                    started: true,
                    done: true,
                    replace,
                });
                return Ok(None);
            }
            // **可重复**那一支从"下标全 0"起步（非降序的起点）；不可重复从 `0..r` 起步
            if replace {
                vec![0; r as usize]
            } else {
                (0..r).collect()
            }
        } else {
            // 标准的下一个组合：从右往左找第一个还能加的下标
            // SAFETY: indices 是本迭代器持有的 list。
            let current = unsafe { &*indices.as_ptr().cast::<crate::ListObject>() };
            let mut next: Vec<i64> = (0..current.len())
                .map(|index| current.item(index).and_then(|v| instance.int_value(v)).unwrap_or(0))
                .collect();
            let mut position = next.len();
            let mut advanced = false;
            while position > 0 {
                position -= 1;
                if replace {
                    // **可重复**：右起第一个还能变大的位置；它右边全部设成同一个值
                    if next[position] + 1 < n {
                        let value = next[position] + 1;
                        for follow in position..next.len() {
                            next[follow] = value;
                        }
                        advanced = true;
                        break;
                    }
                } else if next[position] != (n - (r - position as i64)) {
                    next[position] += 1;
                    for follow in (position + 1)..next.len() {
                        next[follow] = next[follow - 1] + 1;
                    }
                    advanced = true;
                    break;
                }
            }
            if !advanced {
                state.set_kind(crate::builtin_objects::ItStateKind::Combinations {
                    pool,
                    r,
                    indices,
                    started: true,
                    done: true,
                    replace,
                });
                return Ok(None);
            }
            next
        };
        // 存下标（新 list 换旧的）
        let mut stored: Vec<NonNull<Header>> = Vec::with_capacity(positions.len());
        for position in &positions {
            stored.push(instance.new_int(*position));
        }
        let fresh = instance.new_list(stored);
        release(instance, indices);
        state.set_kind(crate::builtin_objects::ItStateKind::Combinations {
            pool,
            r,
            indices: fresh,
            started: true,
            done: false,
            replace,
        });
        // 按下标取池里的项（元组接手新引用）
        let mut items: Vec<NonNull<Header>> = Vec::with_capacity(positions.len());
        for position in &positions {
            let value = pool_list
                .item(*position as usize)
                .expect("下标由算法保证在范围内");
            // SAFETY: 值由池持有，元组要自己那份。
            unsafe { instance.incref_object(value.as_ptr()) };
            items.push(value);
        }
        return Ok(Some(instance.new_tuple(items)));
}

/// `zip` 的推进分支（从 `advance_iterator` 原样搬来）。
fn advance_zip(instance: &Instance, iterator: NonNull<Header>, opcode: u8, depth: usize) -> Result<Option<NonNull<Header>>, ExecError> {
        // **`zip` 取最短** ✓（第 229 轮）：与 `zip_longest` 同一份载荷 ✓ ⇒ 区别只在"**缺项就收摊**" ✓。
        // SAFETY: 类型身份刚确认。
        let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
        let crate::builtin_objects::ItStateKind::Zip { iterators } = state.kind() else {
            return Err(ExecError::Unsupported { opcode, what: "zip 的状态不对" });
        };
        // SAFETY: iterators 是本迭代器持有的 list。
        let list = unsafe { &*iterators.as_ptr().cast::<crate::ListObject>() };
        // 空参数 ⇒ 立刻耗尽 ✓（实测 `list(zip())` ⇒ `[]` ✓，**不报错** ✓）
        if list.is_empty() {
            return Ok(None);
        }
        let mut row: Vec<NonNull<Header>> = Vec::with_capacity(list.len());
        for index in 0..list.len() {
            let inner = list.item(index).expect("下标在范围内");
            match advance_iterator_at(instance, inner, opcode, depth + 1)? {
                Some(item) => row.push(item),
                None => {
                    // **取最短** ✓：有一个到头 ⇒ 本轮已取的**都归还** ✓、整个迭代器收摊 ✓。
                    for item in row {
                        release(instance, item);
                    }
                    return Ok(None);
                }
            }
        }
        return Ok(Some(instance.new_tuple(row)));
}

/// 内建 **`map`** 的推进分支（`P3-41` round 41：从"急求值成列表"改正为惰性）。
///
/// 语义同 `zip`（各 inner 各取一项，**任一耗尽就收摊** ✓）＋ 每行交 `function(*row)` ✓；
/// 函数抛异常 ⇒ 原样上抛（本轮已取的项都归还 ✓）。
fn advance_map(
    instance: &Instance,
    iterator: NonNull<Header>,
    opcode: u8,
    depth: usize,
) -> Result<Option<NonNull<Header>>, ExecError> {
    // SAFETY: 类型身份刚确认。
    let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
    let crate::builtin_objects::ItStateKind::Map {
        function,
        iterators,
    } = state.kind()
    else {
        return Err(ExecError::Unsupported {
            opcode,
            what: "map 的状态不对",
        });
    };
    // SAFETY: iterators 是本迭代器持有的 list。
    let list = unsafe { &*iterators.as_ptr().cast::<crate::ListObject>() };
    if list.is_empty() {
        // `map(f)` 不合法（至少两个实参）⇒ 这里只是防御；空表 ⇒ 立刻耗尽。
        return Ok(None);
    }
    let mut row: Vec<NonNull<Header>> = Vec::with_capacity(list.len());
    for index in 0..list.len() {
        let inner = list.item(index).expect("下标在范围内");
        match advance_iterator_at(instance, inner, opcode, depth + 1)? {
            Some(item) => row.push(item),
            None => {
                for item in row {
                    release(instance, item);
                }
                return Ok(None);
            }
        }
    }
    // **`row` 是 `advance_iterator` 交来的新引用**（round 96 真泄漏修 ✗）：`call_value` 自己会
    // 为实参 `incref` 一份 ✓ ⇒ 这里必须把**本函数的**那份还掉 ✗（先前直接漏还 ⇒ `map` 消费的每个
    // 元素永不释放 ⇒ 官方 `test_genexps` 的「Verify re-use of tuples」拿不到 freelist 复用、
    // 且 `map` 在大流上内存一路涨 ✓）。
    let outcome = call_value(instance, function, &row, &[]);
    for item in row {
        release(instance, item);
    }
    outcome.map(Some)
}

/// 内建 **`filter`** 的推进分支（`P3-41` round 41：从"急求值成列表"改正为惰性）。
///
/// `predicate` 为 `None` ⇒ 按**真值**筛（参照语义 ✓）；否则「谓词为真就让出、为假继续取」✓。
fn advance_filter(
    instance: &Instance,
    iterator: NonNull<Header>,
    opcode: u8,
    depth: usize,
) -> Result<Option<NonNull<Header>>, ExecError> {
    // SAFETY: 类型身份刚确认。
    let state = unsafe { &*iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
    let crate::builtin_objects::ItStateKind::Filter { predicate, inner } = state.kind() else {
        return Err(ExecError::Unsupported {
            opcode,
            what: "filter 的状态不对",
        });
    };
    loop {
        let Some(item) = advance_iterator_at(instance, inner, opcode, depth + 1)? else {
            return Ok(None);
        };
        // **真值判定与"让出那份引用"是两件事**（round 88 真 bug 修 ✗）：先前 `predicate is None`
        // 分支把 `item` 当 `verdict` 一起 `release`，再 `return Ok(Some(item))` ✗ ⇒ **返回的是
        // 已经释放的指针** ⇒ 调用方（`str.join`／`list` 等）拿它再放一次就是双放／堆损坏 ✗
        // （实测最小复现：`prog = '%(p)s' % dict(p="p"); ' '.join(filter(None, [prog]));
        // prog.removeprefix(...)` 在 `PYAWA_QUARANTINE=1` 下报"incref 撞上已释放对象（str）" ✗；
        // 这也让 `test_platform`／`test_random`／`test_urlparse`／`test_webbrowser` 在
        // `PYAWA_DANGLING=1` 下报内存安全类失败 ✓）。
        // 正确口径：**判真值期间 `item` 一直归本函数** ✓；`truthy` 才把那份引用**交出去**，
        // 否则归还 ✓。有 predicate 时 predicate 的返回值另算一份（`call_value` 会 incref 实参 ✓）。
        let truthy = if predicate == instance.singletons().none() {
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
            return Ok(Some(item));
        }
        release(instance, item);
    }
}

/// `zip_longest` 的推进分支（从 `advance_iterator` 原样搬来）。
fn advance_zip_longest(instance: &Instance, iterator: NonNull<Header>, opcode: u8, depth: usize) -> Result<Option<NonNull<Header>>, ExecError> {
        // SAFETY: 类型身份刚确认。
        let state = unsafe {
            &*iterator
                .as_ptr()
                .cast::<crate::builtin_objects::ItStateObject>()
        };
        let crate::builtin_objects::ItStateKind::ZipLongest {
            iterators,
            fillvalue,
        } = state.kind()
        else {
            return Err(ExecError::Unsupported {
                opcode,
                what: "zip_longest 的状态不对",
            });
        };
        // SAFETY: iterators 是本迭代器持有的 list。
        let list = unsafe { &*iterators.as_ptr().cast::<crate::ListObject>() };
        // 空参数 ⇒ 立刻耗尽（实测 `zip_longest()` ⇒ `[]`，**不报错**）
        if list.is_empty() {
            return Ok(None);
        }
        let mut row: Vec<NonNull<Header>> = Vec::with_capacity(list.len());
        let mut items: Vec<Option<NonNull<Header>>> = Vec::with_capacity(list.len());
        let mut any = false;
        for index in 0..list.len() {
            let inner = list.item(index).expect("下标在范围内");
            match advance_iterator_at(instance, inner, opcode, depth + 1)? {
                Some(item) => {
                    any = true;
                    items.push(Some(item));
                }
                None => items.push(None),
            }
        }
        if !any {
            // 全耗尽：把已经攒下的补齐值归还
            for item in items.into_iter().flatten() {
                release(instance, item);
            }
            return Ok(None);
        }
        for item in items {
            match item {
                Some(item) => row.push(item),
                None => {
                    // 补齐值：元组接手一份新引用
                    // SAFETY: fillvalue 由本迭代器持有，存活。
                    unsafe { instance.incref_object(fillvalue.as_ptr()) };
                    row.push(fillvalue);
                }
            }
        }
        return Ok(Some(instance.new_tuple(row)));
}

/// `pairwise` 的推进分支（从 `advance_iterator` 原样搬来）。
fn advance_pairwise(instance: &Instance, iterator: NonNull<Header>, opcode: u8, depth: usize) -> Result<Option<NonNull<Header>>, ExecError> {
        // SAFETY: 类型身份刚确认。
        let state = unsafe {
            &*iterator
                .as_ptr()
                .cast::<crate::builtin_objects::ItStateObject>()
        };
        loop {
            let crate::builtin_objects::ItStateKind::Pairwise { inner, previous } =
                state.kind()
            else {
                return Err(ExecError::Unsupported {
                    opcode,
                    what: "pairwise 的状态不对",
                });
            };
            let Some(item) = advance_iterator_at(instance, inner, opcode, depth + 1)? else {
                // 内层耗尽：上一项那份引用随迭代器一起放着（等 `clear`）
                return Ok(None);
            };
            match previous {
                // 头一项只当"上一项"，不产出
                None => {
                    state.set_kind(crate::builtin_objects::ItStateKind::Pairwise {
                        inner,
                        previous: Some(item),
                    });
                    continue;
                }
                Some(last) => {
                    // 产出 `(上一项, 当前项)`：元组接手两份新引用
                    // SAFETY: 两者都存活。
                    unsafe {
                        instance.incref_object(last.as_ptr());
                        instance.incref_object(item.as_ptr());
                    }
                    let pair = instance.new_tuple(vec![last, item]);
                    // 上一项那份（迭代器持有的那份）归还，换成当前项
                    state.set_kind(crate::builtin_objects::ItStateKind::Pairwise {
                        inner,
                        previous: Some(item),
                    });
                    release(instance, last);
                    return Ok(Some(pair));
                }
            }
        }
}

/// `batched` 的推进分支（从 `advance_iterator` 原样搬来）。
fn advance_batched(instance: &Instance, iterator: NonNull<Header>, opcode: u8, depth: usize) -> Result<Option<NonNull<Header>>, ExecError> {
        // SAFETY: 类型身份刚确认。
        let state = unsafe {
            &*iterator
                .as_ptr()
                .cast::<crate::builtin_objects::ItStateObject>()
        };
        let crate::builtin_objects::ItStateKind::Batched { inner, size, done } = state.kind()
        else {
            return Err(ExecError::Unsupported {
                opcode,
                what: "batched 的状态不对",
            });
        };
        if done {
            return Ok(None);
        }
        let mut batch: Vec<NonNull<Header>> = Vec::with_capacity(size as usize);
        while (batch.len() as i64) < size {
            match advance_iterator_at(instance, inner, opcode, depth + 1)? {
                Some(item) => batch.push(item),
                None => {
                    state.set_kind(crate::builtin_objects::ItStateKind::Batched {
                        inner,
                        size,
                        done: true,
                    });
                    break;
                }
            }
        }
        if batch.is_empty() {
            return Ok(None);
        }
        // `new_tuple` **接手**这些引用（里面已经都是新引用）
        return Ok(Some(instance.new_tuple(batch)));
}

/// `cycle` 的推进分支（从 `advance_iterator` 原样搬来）。
fn advance_cycle(instance: &Instance, iterator: NonNull<Header>, opcode: u8, depth: usize) -> Result<Option<NonNull<Header>>, ExecError> {
        // SAFETY: 类型身份刚确认。
        let state = unsafe {
            &*iterator
                .as_ptr()
                .cast::<crate::builtin_objects::ItStateObject>()
        };
        loop {
            let crate::builtin_objects::ItStateKind::Cycle {
                inner,
                cache,
                filling,
                index,
            } = state.kind()
            else {
                return Err(ExecError::Unsupported {
                    opcode,
                    what: "cycle 的状态不对",
                });
            };
            if filling {
                // 还在从内层取：取到就**边取边缓存**（惰性，实测如此）
                match advance_iterator_at(instance, inner, opcode, depth + 1)? {
                    Some(item) => {
                        // 缓存接手一份引用（`ListObject::append` 的约定），返回值自己那份
                        // SAFETY: item 是存活对象。
                        unsafe { instance.incref_object(item.as_ptr()) };
                        // SAFETY: cache 是本迭代器持有的 list。
                        unsafe { &*cache.as_ptr().cast::<crate::ListObject>() }.append(item);
                        return Ok(Some(item));
                    }
                    None => {
                        state.set_kind(crate::builtin_objects::ItStateKind::Cycle {
                            inner,
                            cache,
                            filling: false,
                            index: 0,
                        });
                        continue;
                    }
                }
            }
            // 重放缓存；缓存为空 ⇒ 耗尽（实测 `cycle([])` ⇒ 空）
            // SAFETY: cache 是本迭代器持有的 list。
            let list = unsafe { &*cache.as_ptr().cast::<crate::ListObject>() };
            if list.is_empty() {
                return Ok(None);
            }
            let length = list.len() as i64;
            let item = list.item(index as usize).expect("游标在范围内");
            // SAFETY: item 由缓存持有，存活。
            unsafe { instance.incref_object(item.as_ptr()) };
            state.set_kind(crate::builtin_objects::ItStateKind::Cycle {
                inner,
                cache,
                filling: false,
                index: (index + 1) % length,
            });
            return Ok(Some(item));
        }
}

/// `accumulate` 的推进分支（从 `advance_iterator` 原样搬来）。
fn advance_accumulate(instance: &Instance, iterator: NonNull<Header>, opcode: u8, depth: usize) -> Result<Option<NonNull<Header>>, ExecError> {
        // SAFETY: 类型身份刚确认。
        let state = unsafe {
            &*iterator
                .as_ptr()
                .cast::<crate::builtin_objects::ItStateObject>()
        };
        let crate::builtin_objects::ItStateKind::Accumulate {
            inner,
            function,
            total,
        } = state.kind()
        else {
            return Err(ExecError::Unsupported {
                opcode,
                what: "accumulate 的状态不对",
            });
        };
        let Some(item) = advance_iterator_at(instance, inner, opcode, depth + 1)? else {
            return Ok(None);
        };
        let Some(previous) = total else {
            // 头一个元素既是累计值也是要吐的值（`total` 自己持一份）
            // SAFETY: item 是存活对象。
            unsafe { instance.incref_object(item.as_ptr()) };
            state.set_kind(crate::builtin_objects::ItStateKind::Accumulate {
                inner,
                function,
                total: Some(item),
            });
            return Ok(Some(item));
        };
        // 有累计函数就走普通调用；没有就按**加法**（本层 `BINARY_OP` 目前只做整数 ⇒ 同口径）
        let next = match function {
            Some(callable) => call_value(instance, callable, &[previous, item], &[]),
            None => concat_public(instance, previous, item, opcode),
        };
        release(instance, item);
        let next = match next {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        // 换上新的累计值（旧的那份归还）
        release(instance, previous);
        // SAFETY: next 是新引用，缓存自己持一份。
        unsafe { instance.incref_object(next.as_ptr()) };
        state.set_kind(crate::builtin_objects::ItStateKind::Accumulate {
            inner,
            function,
            total: Some(next),
        });
        return Ok(Some(next));
}

/// `starmap` 的推进分支（从 `advance_iterator` 原样搬来）。
fn advance_starmap(instance: &Instance, iterator: NonNull<Header>, opcode: u8, depth: usize) -> Result<Option<NonNull<Header>>, ExecError> {
        // SAFETY: 类型身份刚确认。
        let state = unsafe {
            &*iterator
                .as_ptr()
                .cast::<crate::builtin_objects::ItStateObject>()
        };
        let crate::builtin_objects::ItStateKind::Starmap { inner, function } = state.kind() else {
            return Err(ExecError::Unsupported {
                opcode,
                what: "starmap 的状态不对",
            });
        };
        let Some(item) = advance_iterator_at(instance, inner, opcode, depth + 1)? else {
            return Ok(None);
        };
        // 元素要能**展开**成实参：本层认 tuple 与 list（实测 `starmap(pow, [1])` ⇒
        // `'int' object is not iterable`）
        // SAFETY: item 是存活对象。
        let item_type = unsafe { item.as_ref() }.ty();
        let arguments: Option<Vec<NonNull<Header>>> = if instance.hot_type_is(HotId::Tuple, item_type)
        {
            // SAFETY: 类型身份已确认。
            let tuple = unsafe { &*item.as_ptr().cast::<TupleObject>() };
            Some((0..tuple.len()).filter_map(|index| tuple.item(index)).collect())
        } else if instance.hot_type_is(HotId::List, item_type) {
            // SAFETY: 类型身份已确认。
            let list = unsafe { &*item.as_ptr().cast::<crate::ListObject>() };
            Some((0..list.len()).filter_map(|index| list.item(index)).collect())
        } else {
            None
        };
        let result = match arguments {
            Some(arguments) => {
                let outcome = call_value(instance, function, &arguments, &[]);
                outcome
            }
            None => {
                release(instance, item);
                return Err(raise_builtin(
                    instance,
                    "TypeError",
                    "'int' object is not iterable",
                ));
            }
        };
        release(instance, item);
        return result.map(Some);
}

/// `takewhile` 的推进分支（从 `advance_iterator` 原样搬来）。
fn advance_takewhile(instance: &Instance, iterator: NonNull<Header>, opcode: u8, depth: usize) -> Result<Option<NonNull<Header>>, ExecError> {
        // SAFETY: 类型身份刚确认。
        let state = unsafe {
            &*iterator
                .as_ptr()
                .cast::<crate::builtin_objects::ItStateObject>()
        };
        loop {
            let crate::builtin_objects::ItStateKind::FilterLike {
                inner,
                predicate,
                mode,
                state: flag,
            } = state.kind()
            else {
                return Err(ExecError::Unsupported {
                    opcode,
                    what: "谓词迭代器的状态不对",
                });
            };
            // `takewhile` 停过就永久耗尽
            if mode == 0 && flag {
                return Ok(None);
            }
            let Some(item) = advance_iterator_at(instance, inner, opcode, depth + 1)? else {
                return Ok(None);
            };
            // 谓词走**普通调用**（`OM-11` 的 call 槽；异常照上抛）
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
            match mode {
                // `takewhile`：谓词为假 ⇒ 停（这一项**不产出**）
                0 => {
                    if truthy {
                        return Ok(Some(item));
                    }
                    release(instance, item);
                    state.set_kind(crate::builtin_objects::ItStateKind::FilterLike {
                        inner,
                        predicate,
                        mode,
                        state: true,
                    });
                    return Ok(None);
                }
                // `dropwhile`：还没出过 ⇒ 谓词为真就丢；一旦出过就原样给
                1 => {
                    if flag {
                        return Ok(Some(item));
                    }
                    if truthy {
                        release(instance, item);
                        continue;
                    }
                    state.set_kind(crate::builtin_objects::ItStateKind::FilterLike {
                        inner,
                        predicate,
                        mode,
                        state: true,
                    });
                    return Ok(Some(item));
                }
                // `filterfalse`：谓词为真 ⇒ 丢
                _ => {
                    if truthy {
                        release(instance, item);
                        continue;
                    }
                    return Ok(Some(item));
                }
            }
        }
}

/// `chain` 的推进分支（从 `advance_iterator` 原样搬来）。
fn advance_chain(instance: &Instance, iterator: NonNull<Header>, opcode: u8, depth: usize) -> Result<Option<NonNull<Header>>, ExecError> {
        // SAFETY: 类型身份刚确认。
        let state = unsafe {
            &*iterator
                .as_ptr()
                .cast::<crate::builtin_objects::ItStateObject>()
        };
        loop {
            let crate::builtin_objects::ItStateKind::Chain { outer, current } = state.kind() else {
                return Err(ExecError::Unsupported {
                    opcode,
                    what: "chain 的状态不是 Chain",
                });
            };
            if let Some(inner) = current {
                if let Some(item) = advance_iterator_at(instance, inner, opcode, depth + 1)? {
                    return Ok(Some(item));
                }
                // 内层用完 ⇒ 放掉它，换下一个（`None` 那份引用归本迭代器，这里归还）
                release(instance, inner);
                state.set_kind(crate::builtin_objects::ItStateKind::Chain {
                    outer,
                    current: None,
                });
                continue;
            }
            let Some(next_iterable) = advance_iterator_at(instance, outer, opcode, depth + 1)? else {
                return Ok(None);
            };
            // 元素必须是可迭代：`iter_value` 借用入参、返回新引用；不是可迭代就按实测消息报错
            let inner = match iter_value(instance, next_iterable) {
                Ok(inner) => inner,
                Err(error) => {
                    release(instance, next_iterable);
                    return Err(error);
                }
            };
            release(instance, next_iterable);
            state.set_kind(crate::builtin_objects::ItStateKind::Chain {
                outer,
                current: Some(inner),
            });
        }
}

