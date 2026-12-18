#![allow(dead_code)]
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0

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
    Accumulate { total: Option<NonNull<Header>> },
}

pub(crate) struct ChainFrame {
    pub(crate) iterator: NonNull<Header>,
    pub(crate) inner: NonNull<Header>,
    pub(crate) callable: Option<NonNull<Header>>,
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
                (inner, Some(predicate), ChainKind::Filter { mode, started: mode == 1 && flag, done: mode == 0 && flag })
            }
            crate::builtin_objects::ItStateKind::Starmap { inner, function } => {
                (inner, Some(function), ChainKind::StarMap)
            }
            crate::builtin_objects::ItStateKind::Accumulate { inner, function, total } => {
                (inner, function, ChainKind::Accumulate { total })
            }
            _ => {
                return Err(ExecError::Unsupported { opcode: 0, what: "ChainPlan 状态不对" });
            }
        };
        // SAFETY: 各字段由本迭代器持有，存活。
        unsafe {
            instance.incref_object(object.as_ptr());
            instance.incref_object(inner.as_ptr());
            if let Some(callable) = callable {
                instance.incref_object(callable.as_ptr());
            }
            if let ChainKind::Accumulate { total: Some(total) } = &kind {
                instance.incref_object(total.as_ptr());
            }
        }
        Ok(ChainFrame {
            iterator: object,
            inner,
            callable,
            kind,
            item: None,
            script: callable.is_some_and(|callable| instance.type_name(instance.type_of(callable)) == "function"),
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
                    ChainDecision::Predicate(truthy) => {
                        let outcome = self.apply(instance, level, truthy);
                        self.sync_frame(instance, level);
                        match outcome {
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
                        }
                    }
                    ChainDecision::Callback(value) => {
                        let pending_item = self.frames[level].item.take();
                        match &mut self.frames[level].kind {
                            ChainKind::StarMap => {
                                if let Some(item) = pending_item {
                                    unsafe { instance.release_object(item.as_ptr()) };
                                }
                            }
                            ChainKind::Accumulate { total } => {
                                if let Some(item) = pending_item {
                                    unsafe { instance.release_object(item.as_ptr()) };
                                }
                                if let Some(old) = total.replace(instance.retain(value)) {
                                    unsafe { instance.release_object(old.as_ptr()) };
                                }
                            }
                            ChainKind::Filter { .. } => unreachable!("Filter 不应有 Callback"),
                        }
                        self.sync_frame(instance, level);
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
                    // Accumulate 首项：直接作为 total，不调回调。
                    let first_accumulate = matches!(self.frames[level].kind, ChainKind::Accumulate { total: None });
                    if first_accumulate {
                        let first = self.frames[level].item.take().expect("pending item");
                        if let ChainKind::Accumulate { total } = &mut self.frames[level].kind {
                            *total = Some(instance.retain(first));
                        }
                        self.sync_frame(instance, level);
                        if level == 0 { return Ok(ChainStep::Item(first)); }
                        self.pending = Pending::Item(first);
                        self.level = level - 1;
                        continue;
                    }
                    let kind_is_accumulate = matches!(self.frames[level].kind, ChainKind::Accumulate { .. });
                    let callable = self.frames[level].callable;
                    // 默认 accumulate（func=None）：内建加法快路，不挂起。
                    if kind_is_accumulate && callable.is_none() {
                        let ChainKind::Accumulate { total: Some(previous) } = self.frames[level].kind else {
                            unreachable!("首项已处理")
                        };
                        let value = match crate::executor::iter::concat_public(instance, previous, item, 0) {
                            Ok(value) => value,
                            Err(error) => {
                                unsafe { instance.release_object(item.as_ptr()) };
                                self.frames[level].item = None;
                                return Err(error);
                            }
                        };
                        unsafe { instance.release_object(item.as_ptr()) };
                        self.frames[level].item = None;
                        if let ChainKind::Accumulate { total } = &mut self.frames[level].kind {
                            if let Some(old) = total.replace(instance.retain(value)) {
                                unsafe { instance.release_object(old.as_ptr()) };
                            }
                        }
                        self.sync_frame(instance, level);
                        if level == 0 { return Ok(ChainStep::Item(value)); }
                        self.pending = Pending::Item(value);
                        self.level = level - 1;
                        continue;
                    }
                    let args = match &self.frames[level].kind {
                        ChainKind::Filter { .. } => vec![instance.retain(item)],
                        ChainKind::StarMap => match expand_star_args(instance, item) {
                            Ok(args) => args,
                            Err(error) => {
                                unsafe { instance.release_object(item.as_ptr()) };
                                self.frames[level].item = None;
                                return Err(error);
                            }
                        },
                        ChainKind::Accumulate { total: Some(previous) } => {
                            vec![instance.retain(*previous), instance.retain(item)]
                        }
                        ChainKind::Accumulate { total: None } => unreachable!("首项已处理"),
                    };
                    if self.frames[level].script {
                        self.awaiting = Some(level);
                        return Ok(ChainStep::NeedCall { level, args });
                    }
                    let Some(callable) = callable else {
                        for arg in args { unsafe { instance.release_object(arg.as_ptr()) }; }
                        return Err(instance.raise_builtin_error("TypeError", "accumulate 缺少累计函数"));
                    };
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
                        ChainKind::Accumulate { .. } => ChainDecision::Callback(value),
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

    fn sync_frame(&self, instance: &Instance, level: usize) {
        let frame = &self.frames[level];
        let state = unsafe { &*frame.iterator.as_ptr().cast::<crate::builtin_objects::ItStateObject>() };
        match &frame.kind {
            ChainKind::Filter { mode, started, done } => {
                state.set_kind(crate::builtin_objects::ItStateKind::FilterLike {
                    inner: frame.inner,
                    predicate: frame.callable.expect("filter predicate"),
                    mode: *mode,
                    state: if *mode == 0 { *done } else { *started },
                });
            }
            ChainKind::StarMap => {}
            ChainKind::Accumulate { total: Some(total) } => {
                let old = match state.kind() {
                    crate::builtin_objects::ItStateKind::Accumulate { total, .. } => total,
                    _ => None,
                };
                unsafe { instance.incref_object(total.as_ptr()) };
                state.set_kind(crate::builtin_objects::ItStateKind::Accumulate {
                    inner: frame.inner,
                    function: frame.callable,
                    total: Some(*total),
                });
                if let Some(old) = old {
                    unsafe { instance.release_object(old.as_ptr()) };
                }
            }
            ChainKind::Accumulate { total: None } => {}
        }
    }

    pub(crate) fn callable(&self, level: usize) -> Option<NonNull<Header>> {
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
            if let Some(callable) = frame.callable { visit(callable.as_ptr()); }
            if let ChainKind::Accumulate { total: Some(total) } = &frame.kind { visit(total.as_ptr()); }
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
                if let Some(callable) = frame.callable {
                    instance.release_object(callable.as_ptr());
                }
                if let ChainKind::Accumulate { total: Some(total) } = &frame.kind {
                    instance.release_object(total.as_ptr());
                }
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
        || instance.hot_type_is(HotId::Accumulate, ty)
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
            callable: Some(instance.new_int(0)),
            kind: ChainKind::Filter { mode, started: false, done: false },
            item: None,
            script: true,
        }
    }
    fn star_frame(instance: &Instance, inner: NonNull<Header>) -> ChainFrame {
        ChainFrame {
            iterator: instance.retain(inner),
            inner: instance.retain(inner),
            callable: Some(instance.new_int(0)),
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
