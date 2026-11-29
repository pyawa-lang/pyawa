#![allow(dead_code)] // P3b2b-1b 接 driver 后使用

//! **A-4 P3b2b-1a**：`takewhile`／`dropwhile`／`filterfalse` 的持久嵌套状态机。
//!
//! 只做状态机：`step` 返回 `NeedPredicate`／`Item`／`Exhausted`；**不接 driver**（1b 接
//! `FOR_ITER`／`next`／`list` 的迭代器推进挂起）。`level` 指向当前层，`pending` 是子层回传给
//! 父层的 inner 结果；每层持有 inner/predicate 的新引用，异常/中断由 `release` 统一清。

use core::ptr::NonNull;

use crate::instance::Instance;
use crate::{ExecError, Header, HotId};

pub(crate) struct FilterFrame {
    pub(crate) iterator: NonNull<Header>,
    pub(crate) inner: NonNull<Header>,
    pub(crate) predicate: NonNull<Header>,
    pub(crate) mode: u8,
    pub(crate) started: bool,
    pub(crate) done: bool,
    pub(crate) item: Option<NonNull<Header>>,
    /// 测试/1b 判据：谓词是否是脚本函数（1a 的假 continuation 用它决定 NeedPredicate）。
    pub(crate) script: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pending {
    Idle,
    Item(NonNull<Header>),
    Exhausted,
}

pub(crate) enum ChainStep {
    NeedPredicate {
        level: usize,
        item: NonNull<Header>,
    },
    Item(NonNull<Header>),
    Exhausted,
}

impl Pending {
    fn take(&mut self) -> Pending {
        core::mem::replace(self, Pending::Idle)
    }
}

pub(crate) struct ChainPlan {
    pub(crate) frames: Vec<FilterFrame>,
    pub(crate) level: usize,
    pub(crate) pending: Pending,
    pub(crate) awaiting: Option<usize>,
}

impl ChainPlan {
    /// 从根 `FilterLike` 迭代器建计划（根必须是 take/drop/filterfalse）。
    pub(crate) fn new(instance: &Instance, root: NonNull<Header>) -> Result<Self, ExecError> {
        let frame = Self::frame_for(instance, root)?;
        Ok(Self {
            frames: vec![frame],
            level: 0,
            pending: Pending::Idle,
            awaiting: None,
        })
    }

    fn frame_for(instance: &Instance, object: NonNull<Header>) -> Result<FilterFrame, ExecError> {
        // SAFETY: 调用方确认是内建迭代器。
        let state = unsafe { &*object.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
        let crate::builtin_objects::ItStateKind::FilterLike {
            inner,
            predicate,
            mode,
            state: flag,
        } = state.kind()
        else {
            return Err(ExecError::Unsupported {
                opcode: 0,
                what: "FilterLike 状态不对",
            });
        };
        // SAFETY: 各字段由本迭代器持有，存活。
        unsafe {
            instance.incref_object(object.as_ptr());
            instance.incref_object(inner.as_ptr());
            instance.incref_object(predicate.as_ptr());
        }
        Ok(FilterFrame {
            iterator: object,
            inner,
            predicate,
            mode,
            started: mode == 1 && flag,
            done: mode == 0 && flag,
            item: None,
            script: instance.type_name(instance.type_of(predicate)) == "function",
        })
    }

    fn push_child(&mut self, instance: &Instance, object: NonNull<Header>) -> Result<(), ExecError> {
        if self.frames.len() >= instance.recursion_limit() {
            return Err(crate::executor::native_recursion_error(instance));
        }
        let frame = Self::frame_for(instance, object)?;
        self.frames.push(frame);
        Ok(())
    }

    /// 推进一层：`decision` 只在 `awaiting` 时用（脚本谓词子帧返回的 bool）。
    pub(crate) fn step(
        &mut self,
        instance: &Instance,
        decision: Option<bool>,
    ) -> Result<ChainStep, ExecError> {
        loop {
            if let Some(level) = self.awaiting.take() {
                let truthy = decision.ok_or_else(|| {
                    instance.raise_builtin_error("SystemError", "ChainPlan 缺少谓词结果")
                })?;
                match self.apply(instance, level, truthy) {
                    Outcome::Yield(item) => {
                        if level == 0 {
                            return Ok(ChainStep::Item(item));
                        }
                        self.pending = Pending::Item(item);
                        self.level = level - 1;
                        continue;
                    }
                    Outcome::Drop => {
                        self.pending = Pending::Idle;
                        self.level = level;
                        continue;
                    }
                    Outcome::Stop => {
                        if level == 0 {
                            return Ok(ChainStep::Exhausted);
                        }
                        self.pending = Pending::Exhausted;
                        self.level = level - 1;
                        continue;
                    }
                }
            }
            let level = self.level;
            if self.frames[level].done {
                if level == 0 {
                    return Ok(ChainStep::Exhausted);
                }
                self.pending = Pending::Exhausted;
                self.level = level - 1;
                continue;
            }
            match self.pending.take() {
                Pending::Idle => {
                    if self.frames.len() > level + 1 {
                        // 已有子层（上一层拒绝后继续复用，不能重复 push）。
                        self.level = level + 1;
                        continue;
                    }
                    let inner = self.frames[level].inner;
                    if is_filterlike(instance, inner) {
                        self.push_child(instance, inner)?;
                        self.level = level + 1;
                        continue;
                    }
                    match crate::executor::iter_advance::advance_iterator_at(
                        instance, inner, 0, 0,
                    )? {
                        Some(item) => self.pending = Pending::Item(item),
                        None => self.pending = Pending::Exhausted,
                    }
                    continue;
                }
                Pending::Item(item) => {
                    self.frames[level].item = Some(item);
                    if self.frames[level].script {
                        self.awaiting = Some(level);
                        return Ok(ChainStep::NeedPredicate { level, item });
                    }
                    let predicate = self.frames[level].predicate;
                    let value = crate::executor::call::call_value(instance, predicate, &[item], &[])?;
                    let truthy = match instance.truthiness_of(value) {
                        Ok(truthy) => truthy,
                        Err(error) => {
                            // SAFETY: value 归本函数。
                            unsafe { instance.release_object(value.as_ptr()) };
                            return Err(error);
                        }
                    };
                    // SAFETY: value 归本函数。
                    unsafe { instance.release_object(value.as_ptr()) };
                    match self.apply(instance, level, truthy) {
                        Outcome::Yield(item) => {
                            if level == 0 {
                                return Ok(ChainStep::Item(item));
                            }
                            self.pending = Pending::Item(item);
                            self.level = level - 1;
                            continue;
                        }
                        Outcome::Drop => {
                            self.pending = Pending::Idle;
                            self.level = level;
                            continue;
                        }
                        Outcome::Stop => {
                            if level == 0 {
                                return Ok(ChainStep::Exhausted);
                            }
                            self.pending = Pending::Exhausted;
                            self.level = level - 1;
                            continue;
                        }
                    }
                }
                Pending::Exhausted => {
                    self.frames[level].done = true;
                    if level == 0 {
                        return Ok(ChainStep::Exhausted);
                    }
                    self.pending = Pending::Exhausted;
                    self.level = level - 1;
                    continue;
                }
            }
        }
    }

    fn apply(&mut self, instance: &Instance, level: usize, truthy: bool) -> Outcome {
        let frame = &mut self.frames[level];
        match frame.mode {
            0 => {
                if truthy {
                    Outcome::Yield(frame.item.take().expect("pending item"))
                } else {
                    if let Some(item) = frame.item.take() {
                        // SAFETY: frame 持有。
                        unsafe { instance.release_object(item.as_ptr()) };
                    }
                    frame.done = true;
                    Outcome::Stop
                }
            }
            1 => {
                if frame.started || truthy {
                    frame.started = true;
                    Outcome::Yield(frame.item.take().expect("pending item"))
                } else {
                    if let Some(item) = frame.item.take() {
                        unsafe { instance.release_object(item.as_ptr()) };
                    }
                    Outcome::Drop
                }
            }
            _ => {
                if truthy {
                    if let Some(item) = frame.item.take() {
                        unsafe { instance.release_object(item.as_ptr()) };
                    }
                    Outcome::Drop
                } else {
                    Outcome::Yield(frame.item.take().expect("pending item"))
                }
            }
        }
    }

    pub(crate) fn predicate(&self, level: usize) -> NonNull<Header> {
        self.frames[level].predicate
    }

    pub(crate) fn for_each_ref(&self, visit: &mut dyn FnMut(*mut Header)) {
        for frame in &self.frames {
            visit(frame.iterator.as_ptr());
            visit(frame.inner.as_ptr());
            visit(frame.predicate.as_ptr());
            if let Some(item) = frame.item {
                visit(item.as_ptr());
            }
        }
        if let Pending::Item(item) = self.pending {
            visit(item.as_ptr());
        }
    }

    pub(crate) fn release(self, instance: &Instance) {
        if let Pending::Item(item) = self.pending {
            // SAFETY: plan 持有。
            unsafe { instance.release_object(item.as_ptr()) };
        }
        for frame in self.frames {
            if let Some(item) = frame.item {
                // SAFETY: frame 持有。
                unsafe { instance.release_object(item.as_ptr()) };
            }
            // SAFETY: 各一份。
            unsafe {
                instance.release_object(frame.inner.as_ptr());
                instance.release_object(frame.predicate.as_ptr());
                instance.release_object(frame.iterator.as_ptr());
            }
        }
    }
}

enum Outcome {
    Yield(NonNull<Header>),
    Drop,
    Stop,
}

fn is_filterlike(instance: &Instance, object: NonNull<Header>) -> bool {
    let ty = instance.type_of(object);
    instance.hot_type_is(HotId::Takewhile, ty)
        || instance.hot_type_is(HotId::Dropwhile, ty)
        || instance.hot_type_is(HotId::Filterfalse, ty)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(instance: &Instance, inner: NonNull<Header>, mode: u8) -> FilterFrame {
        FilterFrame {
            iterator: instance.retain(inner),
            inner: instance.retain(inner),
            predicate: instance.new_int(0),
            mode,
            started: false,
            done: false,
            item: None,
            script: true,
        }
    }

    fn plan(instance: &Instance, items: &[i64], modes: &[u8]) -> ChainPlan {
        let list = instance.new_list(items.iter().map(|v| instance.new_int(*v)).collect());
        let it = instance.iter_object(list).expect("list iterator");
        let frames = modes.iter().map(|mode| frame(instance, it, *mode)).collect();
        ChainPlan { frames, level: 0, pending: Pending::Idle, awaiting: None }
    }

    #[test]
    fn takewhile_stops_and_does_not_advance_source() {
        let instance = Instance::new();
        let mut p = plan(&instance, &[1, 2, 3], &[0]);
        let ChainStep::NeedPredicate { item, .. } = p.step(&instance, None).expect("need") else { panic!() };
        assert_eq!(instance.int_value(item), Some(1));
        assert!(matches!(p.step(&instance, Some(false)).expect("stop"), ChainStep::Exhausted));
        // 源里 2/3 未被消费（已停）。
        p.release(&instance);
    }

    #[test]
    fn dropwhile_and_filterfalse() {
        let instance = Instance::new();
        let mut p = plan(&instance, &[1, 2, 3], &[1]);
        let ChainStep::NeedPredicate { item, .. } = p.step(&instance, None).unwrap() else { panic!() };
        assert_eq!(instance.int_value(item), Some(1));
        let ChainStep::NeedPredicate { item, .. } = p.step(&instance, Some(false)).unwrap() else { panic!() };
        assert_eq!(instance.int_value(item), Some(2));
        let out = p.step(&instance, Some(true)).unwrap();
        assert!(matches!(out, ChainStep::Item(v) if instance.int_value(v)==Some(2)));
        p.release(&instance);

        let mut p = plan(&instance, &[1, 2, 3], &[2]);
        let ChainStep::NeedPredicate { item, .. } = p.step(&instance, None).unwrap() else { panic!() };
        assert_eq!(instance.int_value(item), Some(1));
        let ChainStep::NeedPredicate { item, .. } = p.step(&instance, Some(true)).unwrap() else { panic!() };
        assert_eq!(instance.int_value(item), Some(2));
        let out = p.step(&instance, Some(false)).unwrap();
        assert!(matches!(out, ChainStep::Item(v) if instance.int_value(v)==Some(2)));
        p.release(&instance);
    }

    #[test]
    fn gc_refs_and_missing_decision_error() {
        let instance = Instance::new();
        let mut p = plan(&instance, &[1, 2], &[0]);
        p.step(&instance, None).unwrap();
        let mut visited = 0usize;
        p.for_each_ref(&mut |_| visited += 1);
        assert!(visited >= 3, "iterator/inner/predicate 都必须可遍历");
        // awaiting 时缺少谓词结果 ⇒ 明确错误；调用方随后 release 清账。
        assert!(p.step(&instance, None).is_err(), "缺结果应报错");
        p.release(&instance);
    }

    #[test]
    fn nested_levels_do_not_cross_items() {
        let instance = Instance::new();
        // 根 takewhile，中层 dropwhile，内层 filterfalse；源 [1,2,3]。
        let mut p = plan(&instance, &[1, 2, 3], &[0, 1, 2]);
        let ChainStep::NeedPredicate { level: 2, item } = p.step(&instance, None).unwrap() else { panic!() };
        assert_eq!(instance.int_value(item), Some(1));
        // filterfalse true ⇒ 丢弃，继续源下一项
        let ChainStep::NeedPredicate { level: 2, item } = p.step(&instance, Some(true)).unwrap() else { panic!() };
        assert_eq!(instance.int_value(item), Some(2));
        // filterfalse false ⇒ 让出到中层 dropwhile
        let ChainStep::NeedPredicate { level: 1, item } = p.step(&instance, Some(false)).unwrap() else { panic!() };
        assert_eq!(instance.int_value(item), Some(2));
        // dropwhile true ⇒ 启动并让出到根 takewhile
        let ChainStep::NeedPredicate { level: 0, item } = p.step(&instance, Some(true)).unwrap() else { panic!() };
        assert_eq!(instance.int_value(item), Some(2));
        let out = p.step(&instance, Some(true)).unwrap();
        assert!(matches!(out, ChainStep::Item(v) if instance.int_value(v)==Some(2)));
        p.release(&instance);
    }
}
