// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub(crate) struct ListBaseline {
    pub(crate) list: NonNull<Header>,
    pub(crate) length: usize,
    pub(crate) version: u64,
}

/// key 阶段收集结果＋后续排序/写回/极值的安全原语。
pub struct KeyStore {
    pub(crate) items: Vec<NonNull<Header>>,
    pub(crate) keys: Vec<NonNull<Header>>,
    pub(crate) reverse: bool,
    pub(crate) list: Option<ListBaseline>,
}

impl KeyStore {
    /// core 内部构造：`items`／`keys`／`list` 都是**新引用**（key 阶段的账）。
    #[allow(dead_code)] // P5a-2b 接线后使用
    pub(crate) fn new(
        items: Vec<NonNull<Header>>,
        keys: Vec<NonNull<Header>>,
        reverse: bool,
        list: Option<(NonNull<Header>, usize, u64)>,
    ) -> Self {
        debug_assert_eq!(items.len(), keys.len());
        Self {
            items,
            keys,
            reverse,
            list: list.map(|(list, length, version)| ListBaseline {
                list,
                length,
                version,
            }),
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn is_reverse(&self) -> bool {
        self.reverse
    }

    /// 按 keys 排好的**稳定**下标排列（比较走 `Instance::order_of`；异常原样优先上抛）。
    pub fn sort_indices(&self, instance: &Instance) -> Result<Vec<usize>, crate::ExecError> {
        // **A-4 P5b-1**：用**显式稳定归并**（bottom-up）替换 `sort_by` 闭包 —— 比较不再
        // 由标准库闭包持有，后续 P5b-2 才能在每次比较处挂起用户 `__lt__`。
        // 稳定性：`<=` 取左（相等保持原序）；比较顺序与 TimSort 不同（Python 不承诺）。
        let n = self.key_len();
        let mut indices: Vec<usize> = (0..n).collect();
        if n < 2 {
            return Ok(indices);
        }
        let mut buffer: Vec<usize> = vec![0usize; n];
        let mut error: Option<crate::ExecError> = None;
        let mut width = 1usize;
        while width < n {
            let mut start = 0usize;
            while start < n {
                let mid = (start + width).min(n);
                let end = (start + 2 * width).min(n);
                if mid < end {
                    let mut left = start;
                    let mut right = mid;
                    let mut out = start;
                    while left < mid && right < end {
                        let take_left = if error.is_some() {
                            true
                        } else {
                            match instance.order_of(self.keys[indices[left]], self.keys[indices[right]])
                            {
                                Ok(Some(Ordering::Less | Ordering::Equal)) => true,
                                Ok(Some(Ordering::Greater)) => false,
                                Ok(None) => {
                                    error = Some(instance.raise_builtin_error(
                                        "TypeError",
                                        &format!(
                                            "'<' not supported between instances of '{}' and '{}'",
                                            instance.type_name(instance.type_of(self.keys[indices[right]])),
                                            instance.type_name(instance.type_of(self.keys[indices[left]]))
                                        ),
                                    ));
                                    true
                                }
                                Err(found) => {
                                    error = Some(found);
                                    true
                                }
                            }
                        };
                        if take_left {
                            buffer[out] = indices[left];
                            left += 1;
                        } else {
                            buffer[out] = indices[right];
                            right += 1;
                        }
                        out += 1;
                    }
                    while left < mid {
                        buffer[out] = indices[left];
                        left += 1;
                        out += 1;
                    }
                    while right < end {
                        buffer[out] = indices[right];
                        right += 1;
                        out += 1;
                    }
                    indices[start..end].copy_from_slice(&buffer[start..end]);
                }
                start = end;
            }
            width *= 2;
        }
        match error {
            Some(error) => Err(error),
            None => Ok(indices),
        }
    }

    pub(crate) fn  key_len(&self) -> usize {
        self.keys.len()
    }

    pub(crate) fn  checked_permutation(&self, instance: &Instance, perm: &[usize]) -> Result<(), crate::ExecError> {
        if perm.len() != self.len() || perm.iter().any(|&index| index >= self.len()) {
            return Err(instance.raise_builtin_error("SystemError", "invalid key permutation"));
        }
        Ok(())
    }

    pub(crate) fn  release_parts(self, instance: &Instance) {
        if let Some(baseline) = self.list {
            // SAFETY: baseline 的 list 那份引用由本结构持有。
            unsafe { instance.release_object(baseline.list.as_ptr()) };
        }
        for item in self.items {
            // SAFETY: 本结构各持一份。
            unsafe { instance.release_object(item.as_ptr()) };
        }
        for key in self.keys {
            // SAFETY: 同上。
            unsafe { instance.release_object(key.as_ptr()) };
        }
    }

    /// 按排列建**新 list**（每项 retain 一次；消费 KeyStore）。
    pub fn into_list_permuted(
        self,
        instance: &Instance,
        perm: &[usize],
    ) -> Result<NonNull<Header>, crate::ExecError> {
        if let Err(error) = self.checked_permutation(instance, perm) {
            self.release_parts(instance);
            return Err(error);
        }
        let items: Vec<NonNull<Header>> = perm
            .iter()
            .map(|&index| instance.retain(self.items[index]))
            .collect();
        let result = instance.new_list(items);
        self.release_parts(instance);
        Ok(result)
    }

    /// `list.sort`：校验基线后把 list 原地按排列重排（失败不写回）。
    pub fn writeback_permuted(
        self,
        instance: &Instance,
        perm: &[usize],
    ) -> Result<(), crate::ExecError> {
        if let Err(error) = self.check_list_version(instance) {
            self.release_parts(instance);
            return Err(error);
        }
        if let Err(error) = self.checked_permutation(instance, perm) {
            self.release_parts(instance);
            return Err(error);
        }
        let baseline = self.list.as_ref().expect("writeback 只用于 list.sort");
        let list = baseline.list;
        // 先把新顺序的元素各 retain 一份（随后弹空旧表、append 转交这份）。
        let items: Vec<NonNull<Header>> = perm
            .iter()
            .map(|&index| instance.retain(self.items[index]))
            .collect();
        // SAFETY: list 是 KeyStore 持有的 list。
        let object = unsafe { &*list.as_ptr().cast::<crate::builtin_objects::containers::ListObject>() };
        while let Some(old) = object.pop_last() {
            // SAFETY: 旧引用由 list 持有。
            unsafe { instance.release_object(old.as_ptr()) };
        }
        for item in items {
            object.append(item);
        }
        self.release_parts(instance);
        Ok(())
    }

    /// `min`／`max`：按 keys 选 item（返回 item 的 retained 引用；消费 KeyStore）。
    pub fn extreme(
        self,
        instance: &Instance,
        want_max: bool,
    ) -> Result<NonNull<Header>, crate::ExecError> {
        if self.items.is_empty() {
            self.release_parts(instance);
            return Err(instance.raise_builtin_error("ValueError", "empty key store"));
        }
        let mut best = 0usize;
        let mut error: Option<crate::ExecError> = None;
        for index in 1..self.items.len() {
            match instance.order_of(self.keys[index], self.keys[best]) {
                Ok(Some(ordering)) => {
                    let better = if want_max {
                        ordering == Ordering::Greater
                    } else {
                        ordering == Ordering::Less
                    };
                    if better {
                        best = index;
                    }
                }
                Ok(None) => {
                    error = Some(instance.raise_builtin_error(
                        "TypeError",
                        &format!(
                            "'<' not supported between instances of '{}' and '{}'",
                            instance.type_name(instance.type_of(self.keys[index])),
                            instance.type_name(instance.type_of(self.keys[best]))
                        ),
                    ));
                    break;
                }
                Err(found) => {
                    error = Some(found);
                    break;
                }
            }
        }
        if let Some(error) = error {
            self.release_parts(instance);
            return Err(error);
        }
        let result = instance.retain(self.items[best]);
        self.release_parts(instance);
        Ok(result)
    }

    /// 仅 `list.sort`：key 前 length/version 基线检测（变化 ⇒ 参照 `ValueError`）。
    pub fn check_list_version(&self, instance: &Instance) -> Result<(), crate::ExecError> {
        let Some(baseline) = self.list.as_ref() else {
            return Ok(());
        };
        // SAFETY: baseline.list 由本结构持有。
        let object = unsafe { &*baseline.list.as_ptr().cast::<crate::builtin_objects::containers::ListObject>() };
        if object.len() != baseline.length || object.version() != baseline.version {
            return Err(instance.raise_builtin_error(
                "ValueError",
                "list modified during sort",
            ));
        }
        Ok(())
    }

    /// GC roots：items/keys（list 引用也在 items 账外单独持有）。
    #[allow(dead_code)] // KeyStore 不再常驻 GC（KeyPlan 才是）；测试/未来可选
    pub(crate) fn for_each_ref(&self, visit: &mut dyn FnMut(*mut Header)) {
        if let Some(baseline) = self.list.as_ref() {
            visit(baseline.list.as_ptr());
        }
        for item in &self.items {
            visit(item.as_ptr());
        }
        for key in &self.keys {
            visit(key.as_ptr());
        }
    }

    /// 放弃 KeyStore（异常路径由 continuation 调用）：归还全部引用。
    pub fn release(self, instance: &Instance) {
        self.release_parts(instance);
    }
}

/// **A-4 P5a-2b**：keys 收齐后的 stdlib continuation（安全闭包；消费 KeyStore）。
pub type KeyContinuation =
    Box<dyn FnOnce(&Instance, KeyStore) -> Result<NonNull<Header>, crate::ExecError> + 'static>;

/// key 阶段状态（挂起前后都由 core 持有；GC roots 走 `NativePlan::Key`）。
pub(crate) struct KeyPlan {
    pub(crate) items: Vec<NonNull<Header>>,
    pub(crate) keys: Vec<NonNull<Header>>,
    pub(crate) index: usize,
    pub(crate) key: Option<NonNull<Header>>,
    pub(crate) reverse: bool,
    pub(crate) list: Option<(NonNull<Header>, usize, u64)>,
    pub(crate) continuation: Option<KeyContinuation>,
}

impl KeyPlan {
    pub(crate) fn new(
        instance: &Instance,
        items: Vec<NonNull<Header>>,
        key: Option<NonNull<Header>>,
        reverse: bool,
        list: Option<(NonNull<Header>, usize, u64)>,
        continuation: KeyContinuation,
    ) -> Self {
        let key = key.map(|callable| instance.retain(callable));
        let list = list.map(|(list, length, version)| (instance.retain(list), length, version));
        Self {
            keys: Vec::with_capacity(items.len()),
            items,
            index: 0,
            key,
            reverse,
            list,
            continuation: Some(continuation),
        }
    }

    pub(crate) fn  check_version(&self, instance: &Instance) -> Result<(), crate::ExecError> {
        let Some((list, length, version)) = self.list else {
            return Ok(());
        };
        // SAFETY: list 由本 plan 持有。
        let object = unsafe { &*list.as_ptr().cast::<crate::builtin_objects::containers::ListObject>() };
        if object.len() != length || object.version() != version {
            return Err(instance.raise_builtin_error("ValueError", "list modified during sort"));
        }
        Ok(())
    }

    pub(crate) fn  into_store(mut self, instance: &Instance) -> KeyStore {
        if let Some(key) = self.key.take() {
            // SAFETY: plan 持有。
            unsafe { instance.release_object(key.as_ptr()) };
        }
        KeyStore::new(self.items, self.keys, self.reverse, self.list)
    }

    #[allow(dead_code)] // KeyStore 不再常驻 GC（KeyPlan 才是）；测试/未来可选
    pub(crate) fn for_each_ref(&self, visit: &mut dyn FnMut(*mut Header)) {
        if let Some((list, _, _)) = self.list {
            visit(list.as_ptr());
        }
        if let Some(key) = self.key {
            visit(key.as_ptr());
        }
        for item in &self.items {
            visit(item.as_ptr());
        }
        for key in &self.keys {
            visit(key.as_ptr());
        }
    }

    /// 放弃 KeyStore（异常路径由 continuation 调用）：归还全部引用。
    pub fn release(self, instance: &Instance) {
        if let Some((list, _, _)) = self.list {
            // SAFETY: plan 持有。
            unsafe { instance.release_object(list.as_ptr()) };
        }
        if let Some(key) = self.key {
            // SAFETY: plan 持有。
            unsafe { instance.release_object(key.as_ptr()) };
        }
        for item in self.items {
            // SAFETY: plan 持有。
            unsafe { instance.release_object(item.as_ptr()) };
        }
        for key in self.keys {
            // SAFETY: plan 持有。
            unsafe { instance.release_object(key.as_ptr()) };
        }
    }
}

/// **A-4 P5a-2b**：stdlib 四入口的统一 key 阶段驱动。
///
/// `items` 的所有权交给本函数（新引用）；`key` 为 `None` 时同步完成；脚本 key 会挂起，
/// 返回 [`crate::ExecError::DeferredScriptCall`]（driver 负责压子帧并在返回后
/// `NativePlan::Key` 续跑）。keys 收齐后调用 `continuation` 并返回它的结果。
pub fn keyed(
    instance: &Instance,
    items: Vec<NonNull<Header>>,
    key: Option<NonNull<Header>>,
    reverse: bool,
    list: Option<(NonNull<Header>, usize, u64)>,
    continuation: KeyContinuation,
) -> Result<NonNull<Header>, crate::ExecError> {
    let plan = KeyPlan::new(instance, items, key, reverse, list, continuation);
    advance_key_plan(instance, plan, None)
}

/// 推进 key 阶段：`first_key` 是刚返回的一个 key（driver 恢复时用）。
pub(crate) fn advance_key_plan(
    instance: &Instance,
    mut plan: KeyPlan,
    first_key: Option<NonNull<Header>>,
) -> Result<NonNull<Header>, crate::ExecError> {
    if let Some(key) = first_key {
        plan.keys.push(key);
        plan.index += 1;
    }
    loop {
        if plan.index >= plan.items.len() {
            let continuation = plan.continuation.take().expect("只 finish 一次");
            let store = plan.into_store(instance);
            return continuation(instance, store);
        }
        if let Err(error) = plan.check_version(instance) {
            plan.release(instance);
            return Err(error);
        }
        let item = plan.items[plan.index];
        let Some(key_callable) = plan.key else {
            plan.keys.push(instance.retain(item));
            plan.index += 1;
            continue;
        };
        // 类作为 key（如 `cmp_to_key` 生成的 K）：走普通调用，避免 NativeChild 完成模式
        // 被类实例化的 `__init__` 抢走（那会把 __init__ 的 None 当成 key）。
        if instance.is_type_object(key_callable) {
            let outcome = crate::executor::call::call_value(instance, key_callable, &[item], &[]);
            match outcome {
                Ok(value) => {
                    plan.keys.push(value);
                    plan.index += 1;
                    continue;
                }
                Err(error) => {
                    plan.release(instance);
                    return Err(error);
                }
            }
        }
        let Some(caller) = instance.current_frame() else {
            // 无 caller 帧（非 execute 路径）：退回一次性原生调用，语义与旧路径一致。
            let outcome = crate::executor::call::call_value(instance, key_callable, &[item], &[]);
            match outcome {
                Ok(value) => {
                    plan.keys.push(value);
                    plan.index += 1;
                    continue;
                }
                Err(error) => {
                    plan.release(instance);
                    return Err(error);
                }
            }
        };
        // SAFETY: 当前帧存活。
        let caller = unsafe { &*caller.as_ptr().cast::<crate::frame::Frame>() };
        caller.set_native_plan(crate::frame::NativePlan::Key(plan));
        caller.set_call_completion(crate::frame::CallCompletion::NativeChild);
        match crate::executor::call::call_callable(
            instance,
            key_callable,
            None,
            vec![instance.retain(item)],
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
                let mut plan = match caller.take_native_plan() {
                    Some(crate::frame::NativePlan::Key(plan)) => plan,
                    _ => unreachable!("刚存 KeyPlan"),
                };
                // 原生 key 直接返回（脚本 key 不会走到这里）。
                plan.keys.push(value);
                plan.index += 1;
                // 回到循环，继续下一项（可能再挂起）。
                return advance_after_native(instance, plan);
            }
        }
    }
}

pub(crate) fn advance_after_native(
    instance: &Instance,
    mut plan: KeyPlan,
) -> Result<NonNull<Header>, crate::ExecError> {
    // 简单复用：把当前 index 之前已收好，继续由 advance_key_plan 驱动（first_key=None）。
    loop {
        if plan.index >= plan.items.len() {
            let continuation = plan.continuation.take().expect("只 finish 一次");
            let store = plan.into_store(instance);
            return continuation(instance, store);
        }
        if let Err(error) = plan.check_version(instance) {
            plan.release(instance);
            return Err(error);
        }
        let item = plan.items[plan.index];
        let Some(key_callable) = plan.key else {
            plan.keys.push(instance.retain(item));
            plan.index += 1;
            continue;
        };
        let Some(caller) = instance.current_frame() else {
            match crate::executor::call::call_value(instance, key_callable, &[item], &[]) {
                Ok(value) => {
                    plan.keys.push(value);
                    plan.index += 1;
                    continue;
                }
                Err(error) => {
                    plan.release(instance);
                    return Err(error);
                }
            }
        };
        // SAFETY: 当前帧存活。
        let caller = unsafe { &*caller.as_ptr().cast::<crate::frame::Frame>() };
        caller.set_native_plan(crate::frame::NativePlan::Key(plan));
        caller.set_call_completion(crate::frame::CallCompletion::NativeChild);
        match crate::executor::call::call_callable(
            instance,
            key_callable,
            None,
            vec![instance.retain(item)],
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
                plan = match caller.take_native_plan() {
                    Some(crate::frame::NativePlan::Key(plan)) => plan,
                    _ => unreachable!("刚存 KeyPlan"),
                };
                plan.keys.push(value);
                plan.index += 1;
                return advance_after_native(instance, plan);
            }
        }
    }
}

/// **A-4 P5b-2a**：显式稳定归并的状态（每对只比较 **`right < left`**：true 取右、false 取左，
/// 相等自然取左）。同型用户脚本 `__lt__` 时返回 [`SortStep::NeedChild`] 挂起；内建/非脚本
/// 仍走 `Instance::order_of`。reflected／NotImplemented／子类优先级留 P5b-2b。
#[allow(dead_code)] // P5b-2b 接 stdlib epilogue 后使用
pub(crate) struct SortState {
    pub(crate) keys: Vec<NonNull<Header>>,
    pub(crate) reverse: bool,
    pub(crate) indices: Vec<usize>,
    pub(crate) buffer: Vec<usize>,
    pub(crate) width: usize,
    pub(crate) start: usize,
    pub(crate) mid: usize,
    pub(crate) end: usize,
    pub(crate) left: usize,
    pub(crate) right: usize,
    pub(crate) out: usize,
}

#[allow(dead_code)] // P5b-2b 使用
pub(crate) enum SortStep {
    Done(Vec<usize>),
    /// `right < left` 需要脚本 `__lt__`：调用方把 `state` 存进 `NativePlan::Sort`，跑子帧，
    /// 返回 bool 后把 state 交回 `advance_sort`。
    NeedChild {
        state: Box<SortState>,
        dunder: NonNull<Header>,
        this: NonNull<Header>,
        right_key: NonNull<Header>,
        left_key: NonNull<Header>,
    },
}

impl SortState {
    #[allow(dead_code)] // P5b-2b 使用
    pub(crate) fn new(keys: Vec<NonNull<Header>>, reverse: bool) -> Self {
        let n = keys.len();
        Self {
            keys,
            reverse,
            indices: (0..n).collect(),
            buffer: vec![0usize; n],
            width: 1,
            start: 0,
            mid: 0,
            end: 0,
            left: 0,
            right: 0,
            out: 0,
        }
    }

    pub(crate) fn for_each_ref(&self, visit: &mut dyn FnMut(*mut Header)) {
        for key in &self.keys {
            visit(key.as_ptr());
        }
    }

    pub(crate) fn release(self, instance: &Instance) {
        for key in self.keys {
            // SAFETY: SortState 各持一份。
            unsafe { instance.release_object(key.as_ptr()) };
        }
    }
}

/// 同型、实例方法、脚本 `__lt__`（reflected/NotImplemented 不在此处理，P5b-2b）。
pub(crate) fn script_lt(instance: &Instance, right: NonNull<Header>, left: NonNull<Header>)
    -> Option<(NonNull<Header>, NonNull<Header>)>
{
    if instance.type_of(right) != instance.type_of(left) {
        return None;
    }
    crate::executor::call::script_instance_method(instance, right, "__lt__")
}

/// 推进一步；`last_decision` 是刚返回的 `right < left` bool（挂起恢复时用）。
#[allow(dead_code)] // P5b-2b 使用
pub(crate) fn advance_sort(
    instance: &Instance,
    mut state: SortState,
    last_decision: Option<bool>,
) -> Result<SortStep, crate::ExecError> {
    let n = state.keys.len();
    let mut take = last_decision;
    loop {
        if state.width >= n {
            // 2a 的 Done 只交 permutation；keys 的引用在这里回账（2b 会把 keys 交给 epilogue）。
            for key in state.keys.drain(..) {
                // SAFETY: SortState 各持一份。
                unsafe { instance.release_object(key.as_ptr()) };
            }
            return Ok(SortStep::Done(state.indices));
        }
        if state.start >= n {
            state.width *= 2;
            state.start = 0;
            continue;
        }
        if state.mid == 0 && state.end == 0 {
            state.mid = (state.start + state.width).min(n);
            state.end = (state.start + 2 * state.width).min(n);
            if state.mid >= state.end {
                state.start = state.end;
                state.mid = 0;
                state.end = 0;
                continue;
            }
            state.left = state.start;
            state.right = state.mid;
            state.out = state.start;
        }
        if state.left >= state.mid {
            while state.right < state.end {
                state.buffer[state.out] = state.indices[state.right];
                state.out += 1;
                state.right += 1;
            }
            state.indices[state.start..state.end]
                .copy_from_slice(&state.buffer[state.start..state.end]);
            state.start = state.end;
            state.mid = 0;
            state.end = 0;
            take = None;
            continue;
        }
        if state.right >= state.end {
            while state.left < state.mid {
                state.buffer[state.out] = state.indices[state.left];
                state.out += 1;
                state.left += 1;
            }
            state.indices[state.start..state.end]
                .copy_from_slice(&state.buffer[state.start..state.end]);
            state.start = state.end;
            state.mid = 0;
            state.end = 0;
            take = None;
            continue;
        }
        let decision = if let Some(decision) = take.take() {
            decision
        } else {
            let right_key = state.keys[state.indices[state.right]];
            let left_key = state.keys[state.indices[state.left]];
            // 升序比 `right < left`；reverse 比 `left < right`（true 都表示"取 right"）。
            let (first, second) = if state.reverse {
                (left_key, right_key)
            } else {
                (right_key, left_key)
            };
            if let Some((dunder, this)) = script_lt(instance, first, second) {
                return Ok(SortStep::NeedChild {
                    state: Box::new(state),
                    dunder,
                    this,
                    right_key: first,
                    left_key: second,
                });
            }
            match instance.order_of(first, second) {
                Ok(Some(Ordering::Less)) => true,
                Ok(Some(_)) => false,
                Ok(None) => {
                    state.release(instance);
                    return Err(instance.raise_builtin_error(
                        "TypeError",
                        &format!(
                            "'<' not supported between instances of '{}' and '{}'",
                            instance.type_name(instance.type_of(first)),
                            instance.type_name(instance.type_of(second))
                        ),
                    ));
                }
                Err(error) => {
                    state.release(instance);
                    return Err(error);
                }
            }
        };
        if decision {
            state.buffer[state.out] = state.indices[state.right];
            state.right += 1;
        } else {
            state.buffer[state.out] = state.indices[state.left];
            state.left += 1;
        }
        state.out += 1;
    }
}


impl SortState {
    pub(crate) fn pending_keys(&self) -> Option<(NonNull<Header>, NonNull<Header>)> {
        if self.left < self.mid && self.right < self.end {
            Some((
                self.keys[self.indices[self.right]],
                self.keys[self.indices[self.left]],
            ))
        } else {
            None
        }
    }
}

/// **A-4 P5b-2b**：排序 epilogue（stdlib 安全闭包；消费 KeyStore＋perm）。
pub type SortEpilogue =
    Box<dyn FnOnce(&Instance, KeyStore, Vec<usize>) -> Result<NonNull<Header>, crate::ExecError> + 'static>;

