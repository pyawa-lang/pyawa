#![allow(dead_code)]

//! **A-4 P3b2b**：FilterLike／starmap 的持久嵌套状态机（level/pending 协议）。
//!
//! `ChainFrame` 统一三类迭代器：`Filter{mode,started,done}`、`StarMap`（2b 加 Accumulate）。
//! 回调可能是脚本 ⇒ `NeedCall` 把 args 交给 driver；bool 结果包 `Predicate`，其他包
//! `Callback`。每层持有 iterator/inner/callable/item 的新引用，`release` 一处清账。

use core::ptr::NonNull;

use crate::instance::Instance;
use crate::{ExecError, Header, HotId};

pub(crate) enum ChainKind {
    Filter { mode: u8, started: bool, done: bool },
    StarMap,
}

pub(crate) struct ChainFrame {
    pub(crate) iterator: NonNull<Header>,
    pub(crate) inner: NonNull<Header>,
    pub(crate) callable: NonNull<Header>,
    pub(crate) kind: ChainKind,
    pub(crate) item: Option<NonNull<Header>>,
    pub(crate) script: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pending {
    Idle,
    Item(NonNull<Header>),
    Exhausted,
}

pub(crate) enum ChainDecision {
    Predicate(bool),
    Callback(NonNull<Header>),
}

pub(crate) enum ChainStep {
    NeedCall {
        level: usize,
        /// **已 retain** 的实参；调用方/异常路径负责归还。
        args: Vec<NonNull<Header>>,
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
    pub(crate) frames: Vec<ChainFrame>,
    pub(crate) level: usize,
    pub(crate) pending: Pending,
    pub(crate) awaiting: Option<usize>,
}

impl ChainPlan {
    pub(crate) fn new(instance: &Instance, root: NonNull<Header>) -> Result<Self, ExecError> {
        let frame = Self::frame_for(instance, root)?;
        Ok(Self { frames: vec![frame], level: 0, pending: Pending::Idle, awaiting: None })
    }

    fn frame_for(instance: &Instance, object: NonNull<Header>) -> Result<ChainFrame, ExecError> {
        // SAFETY: 调用方确认是内建迭代器。
        let state = unsafe { &*object.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
        let (inner, callable, kind) = match state.kind() {
            crate::builtin_objects::ItStateKind::FilterLike { inner, predicate, mode, state: flag } => {
                (inner, predicate, ChainKind::Filter { mode, started: mode == 1 && flag, done: mode == 0 && flag })
            }
            crate::builtin_objects::ItStateKind::Starmap { inner, function } => {
                (inner, function, ChainKind::StarMap)
            }
            _ => {
                return Err(ExecError::Unsupported { opcode: 0, what: "ChainPlan 状态不对" });
            }
        };
        // SAFETY: 各字段由本迭代器持有，存活。
        unsafe {
            instance.incref_object(object.as_ptr());
            instance.incref_object(inner.as_ptr());
            instance.incref_object(callable.as_ptr());
        }
        Ok(ChainFrame {
            iterator: object,
            inner,
            callable,
            kind,
            item: None,
            script: instance.type_name(instance.type_of(callable)) == "function",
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

    pub(crate) fn step(
        &mut self,
        instance: &Instance,
        mut decision: Option<ChainDecision>,
    ) -> Result<ChainStep, ExecError> {
        loop {
            if let Some(level) = self.awaiting.take() {
                let decision = decision.take().ok_or_else(|| {
                    instance.raise_builtin_error("SystemError", "ChainPlan 缺少回调结果")
                })?;
                match decision {
                    ChainDecision::Predicate(truthy) => match self.apply(instance, level, truthy) {
                        Outcome::Yield(item) => {
                            if level == 0 { return Ok(ChainStep::Item(item)); }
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
                            if level == 0 { return Ok(ChainStep::Exhausted); }
                            self.pending = Pending::Exhausted;
                            self.level = level - 1;
                            continue;
                        }
                    },
                    ChainDecision::Callback(value) => {
                        // 只有 StarMap 走这里；2b 的 Accumulate 会更新 total。
                        if let Some(item) = self.frames[level].item.take() {
                            // SAFETY: 本层持有 tuple/list。
                            unsafe { instance.release_object(item.as_ptr()) };
                        }
                        if level == 0 { return Ok(ChainStep::Item(value)); }
                        self.pending = Pending::Item(value);
                        self.level = level - 1;
                        continue;
                    }
                }
            }
            let level = self.level;
            if self.frames[level].done() {
                if level == 0 { return Ok(ChainStep::Exhausted); }
                self.pending = Pending::Exhausted;
                self.level = level - 1;
                continue;
            }
            match self.pending.take() {
                Pending::Idle => {
                    if self.frames.len() > level + 1 {
                        self.level = level + 1;
                        continue;
                    }
                    let inner = self.frames[level].inner;
                    if is_chain(instance, inner) {
                        self.push_child(instance, inner)?;
                        self.level = level + 1;
                        continue;
                    }
                    match crate::executor::iter_advance::advance_iterator_at(instance, inner, 0, 0)? {
                        Some(item) => self.pending = Pending::Item(item),
                        None => self.pending = Pending::Exhausted,
                    }
                    continue;
                }
                Pending::Item(item) => {
                    self.frames[level].item = Some(item);
                    let args = match &self.frames[level].kind {
                        ChainKind::Filter { .. } => vec![instance.retain(item)],
                        ChainKind::StarMap => match expand_star_args(instance, item) {
                            Ok(args) => args,
                            Err(error) => {
                                // SAFETY: item 由本层持有。
                                unsafe { instance.release_object(item.as_ptr()) };
                                self.frames[level].item = None;
                                return Err(error);
                            }
                        },
                    };
                    if self.frames[level].script {
                        self.awaiting = Some(level);
                        return Ok(ChainStep::NeedCall { level, args });
                    }
                    let callable = self.frames[level].callable;
                    let value = match crate::executor::call::call_value(instance, callable, &args, &[]) {
                        Ok(value) => value,
                        Err(error) => {
                            for arg in args { unsafe { instance.release_object(arg.as_ptr()) }; }
                            return Err(error);
                        }
                    };
                    for arg in args { unsafe { instance.release_object(arg.as_ptr()) }; }
                    let next_decision = match self.frames[level].kind {
                        ChainKind::Filter { .. } => match instance.truthiness_of(value) {
                            Ok(truthy) => {
                                unsafe { instance.release_object(value.as_ptr()) };
                                ChainDecision::Predicate(truthy)
                            }
                            Err(error) => {
                                unsafe { instance.release_object(value.as_ptr()) };
                                return Err(error);
                            }
                        },
                        ChainKind::StarMap => ChainDecision::Callback(value),
                    };
                    self.awaiting = Some(level);
                    decision = Some(next_decision);
                    continue;
                }
                Pending::Exhausted => {
                    self.frames[level].mark_done();
                    if level == 0 { return Ok(ChainStep::Exhausted); }
                    self.pending = Pending::Exhausted;
                    self.level = level - 1;
                    continue;
                }
            }
        }
    }

    fn apply(&mut self, instance: &Instance, level: usize, truthy: bool) -> Outcome {
        let frame = &mut self.frames[level];
        let ChainKind::Filter { mode, started, done } = &mut frame.kind else {
            unreachable!("非 Filter 不应走 bool");
        };
        match *mode {
            0 => {
                if truthy {
                    Outcome::Yield(frame.item.take().expect("pending item"))
                } else {
                    if let Some(item) = frame.item.take() {
                        unsafe { instance.release_object(item.as_ptr()) };
                    }
                    *done = true;
                    Outcome::Stop
                }
            }
            1 => {
                if *started || truthy {
                    *started = true;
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

    pub(crate) fn callable(&self, level: usize) -> NonNull<Header> {
        self.frames[level].callable
    }

    pub(crate) fn kind_at(&self, level: usize) -> &ChainKind {
        &self.frames[level].kind
    }

    pub(crate) fn awaiting_kind(&self) -> Option<&ChainKind> {
        self.awaiting.map(|level| &self.frames[level].kind)
    }

    pub(crate) fn for_each_ref(&self, visit: &mut dyn FnMut(*mut Header)) {
        for frame in &self.frames {
            visit(frame.iterator.as_ptr());
            visit(frame.inner.as_ptr());
            visit(frame.callable.as_ptr());
            if let Some(item) = frame.item { visit(item.as_ptr()); }
        }
        if let Pending::Item(item) = self.pending { visit(item.as_ptr()); }
    }

    pub(crate) fn release(self, instance: &Instance) {
        if let Pending::Item(item) = self.pending {
            unsafe { instance.release_object(item.as_ptr()) };
        }
        for frame in self.frames {
            if let Some(item) = frame.item {
                unsafe { instance.release_object(item.as_ptr()) };
            }
            unsafe {
                instance.release_object(frame.inner.as_ptr());
                instance.release_object(frame.callable.as_ptr());
                instance.release_object(frame.iterator.as_ptr());
            }
        }
    }
}

impl ChainFrame {
    fn done(&self) -> bool {
        matches!(self.kind, ChainKind::Filter { done: true, .. })
    }
    fn mark_done(&mut self) {
        if let ChainKind::Filter { done, .. } = &mut self.kind { *done = true; }
    }
}

enum Outcome { Yield(NonNull<Header>), Drop, Stop }

fn is_chain(instance: &Instance, object: NonNull<Header>) -> bool {
    let ty = instance.type_of(object);
    instance.hot_type_is(HotId::Takewhile, ty)
        || instance.hot_type_is(HotId::Dropwhile, ty)
        || instance.hot_type_is(HotId::Filterfalse, ty)
        || instance.hot_type_is(HotId::Starmap, ty)
}

fn expand_star_args(instance: &Instance, item: NonNull<Header>) -> Result<Vec<NonNull<Header>>, ExecError> {
    if let Some(items) = instance.tuple_items(item) {
        return Ok(items.into_iter().map(|v| instance.retain(v)).collect());
    }
    if let Some(items) = instance.list_items(item) {
        return Ok(items.into_iter().map(|v| instance.retain(v)).collect());
    }
    let ty = instance.type_name(instance.type_of(item));
    Err(instance.raise_builtin_error("TypeError", &format!("'{ty}' object is not iterable")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter_frame(instance: &Instance, inner: NonNull<Header>, mode: u8) -> ChainFrame {
        ChainFrame {
            iterator: instance.retain(inner),
            inner: instance.retain(inner),
            callable: instance.new_int(0),
            kind: ChainKind::Filter { mode, started: false, done: false },
            item: None,
            script: true,
        }
    }
    fn star_frame(instance: &Instance, inner: NonNull<Header>) -> ChainFrame {
        ChainFrame {
            iterator: instance.retain(inner),
            inner: instance.retain(inner),
            callable: instance.new_int(0),
            kind: ChainKind::StarMap,
            item: None,
            script: true,
        }
    }
    fn plan(instance: &Instance, items: &[i64], kinds: &[u8]) -> ChainPlan {
        let list = instance.new_list(items.iter().map(|v| instance.new_int(*v)).collect());
        let it = instance.iter_object(list).expect("list iterator");
        let frames = kinds.iter().map(|k| match k {
            0..=2 => filter_frame(instance, it, *k),
            _ => star_frame(instance, it),
        }).collect();
        ChainPlan { frames, level: 0, pending: Pending::Idle, awaiting: None }
    }

    #[test]
    fn filter_modes() {
        let instance = Instance::new();
        let mut p = plan(&instance, &[1, 2, 3], &[0]);
        let ChainStep::NeedCall { args, .. } = p.step(&instance, None).unwrap() else { panic!() };
        assert_eq!(instance.int_value(args[0]), Some(1));
        p.step(&instance, Some(ChainDecision::Predicate(false))).unwrap();
        p.release(&instance);
    }

}
