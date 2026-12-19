// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-1（round 292）**：内建容器 `repr` 的**显式 worklist**（`PLAN §12.22` 的 A 本体第一轮）。
//!
//! # 为什么
//!
//! 旧实现里 `list`／`tuple`／`dict`／`set` 的 `repr` 彼此**Rust 递归**（每嵌套一层多一摞原生栈帧），
//! 深度只能靠宿主声明的原生预算守（`D1`：CLI 声明 1000；ABI／嵌入／wasm 未声明默认 64）——
//! 小栈宿主到不了参照的语义额度 `recursion_limit`（默认 1000）。
//!
//! 本模块把"正在生成中的容器"放一个**堆上的工作栈**：每帧只记自己的位置、已写文本与
//! "待写后缀"状态（`[`／`(`／`{`、分隔符 `, `、`k: `、set 的 `frozenset({` 与尾部 `})`）。
//! 于是内建容器嵌套**不吃 Rust 原生栈**，深度口径改用语义额度 `recursion_limit`
//! （`Instance::enter_repr`，`setrecursionlimit` 可到 10000）。
//!
//! # 与旧实现逐字节一致
//!
//! 四个槽的拼接口径原样复刻（空容器、单元素元组、`dict` 的 `k: v`、`set`／`frozenset` 的
//! 精确／子类形式、循环标记 `[...]`／`(...)`／`{...}`）；元素文本仍由
//! [`crate::executor::protocol::element_repr`] 产生（用户 `__repr__` 协议与 D1 预算不变）。
//!
//! 只有"**内建容器且其 `repr` 仍由内建槽实现**"的元素才会被压帧；其余（标量、用户对象、
//! 覆写了 `__repr__` 的容器子类、换了 repr 槽的子类如 `mappingproxy`、宿主对象、实例字典里
//! 有 `__repr__` 项的对象）一律走原 `element_repr` 路径 —— 语义与副作用保持原样。

use super::prelude::*;
use super::*;
use crate::HotId;

/// 可堆化的内建容器 `repr` 家族（`frozenset` 与 `set` 同槽，靠帧里的类型信息区分形式）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContainerKind {
    List,
    Tuple,
    Dict,
    Set,
}

impl ContainerKind {
    /// 自引用时参照给的循环标记（与旧递归实现同一处口径）。
    fn cycle_text(self) -> &'static str {
        match self {
            Self::List => "[...]",
            Self::Tuple => "(...)",
            Self::Dict | Self::Set => "{...}",
        }
    }
}

/// `dict` 帧当前在渲染键还是值（`k: v` 的拼接状态）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum DictPhase {
    Key,
    Value,
}

/// 子元素文本回来时要落到哪一格（分隔符已在 `step` 里先写好）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    None,
    Item,
    DictKey,
    DictValue,
}

/// 一帧的迭代状态（载荷指针由 [`Frame::object`] 持有引用保证存活）。
enum Body {
    List {
        index: usize,
        /// 正在渲染的元素（**本帧持有**一份引用；文本回填后释放）。
        pending: Option<NonNull<Header>>,
    },
    Tuple {
        index: usize,
    },
    Dict {
        /// 与旧实现同口径：进入本帧时取一次条目快照（借用裸指针）。
        entries: Vec<(NonNull<Header>, NonNull<Header>)>,
        index: usize,
        phase: DictPhase,
    },
    Set {
        /// 与旧实现同口径：进入本帧时取一次元素快照（借用裸指针）。
        items: Vec<NonNull<Header>>,
        index: usize,
        /// 精确 `set` ⇒ `{...}`；其余（`frozenset`／子类）尾部多一个 `)`。
        exact_set: bool,
    },
}

/// 驱动的一步：要么完成并交回文本，要么先要一个子元素的文本。
pub(crate) enum Step {
    NeedChild(NonNull<Header>),
    Done(String),
}

/// 一帧：一个正在生成中的内建容器。
struct Frame<'a> {
    instance: &'a Instance,
    /// 容器对象（本帧**持有**一份引用：生成期间即使被父容器改表摘掉也不悬垂）。
    object: NonNull<Header>,
    /// `repr_guard` 的地址链守卫（`Drop` 时摘除 ⇒ 循环检测与旧实现同口径，错误路径也生效）。
    /// 字段本身不被读取，只在帧析构时由 `Drop` 触发 —— 下划线前缀表明这是 **RAII 字段**。
    _scope: crate::instance::ReprScope<'a>,
    text: String,
    body: Body,
    expecting: Expect,
}

/// **A-4 P4b-1**：一帧的可恢复快照（**无生命周期**，可放进 `Frame.suspension`）。
///
/// 语义：把"容器引用/位置/已写文本/待回填状态/pending 元素/`repr_guard` 地址"搬出来；
/// `guard` 是**仍然留在地址链上**的条目（挂起期间循环守卫必须保活），恢复时由
/// [`ReprScope::adopt`] 接手、`Drop` 时摘除。**不是 RAII 值**：不实现 `Drop`（它需要
/// `&Instance`）；消费方必须 `from_resume`（交给 Frame）或 `release`（放弃）。
pub(crate) struct ReprResume {
    object: NonNull<Header>,
    guard: usize,
    text: String,
    body: Body,
    expecting: Expect,
}

impl ReprResume {
    /// **A-4 P4b-2**：遍历快照持有的引用（容器 + 正在等待的 list 元素），供 GC 根使用。
    pub(crate) fn for_each_ref(&self, visit: &mut dyn FnMut(*mut Header)) {
        visit(self.object.as_ptr());
        if let Body::List {
            pending: Some(item),
            ..
        } = &self.body
        {
            visit(item.as_ptr());
        }
    }

    /// **放弃**这份快照：归还容器/pending 那份引用，并摘掉 `repr_guard` 条目。
    pub(crate) fn release(self, instance: &Instance) {
        if let Body::List { pending: Some(item), .. } = &self.body {
            // SAFETY: 这份由快照（原 Frame）持有。
            unsafe { instance.release_object(item.as_ptr()) };
        }
        // SAFETY: 容器那份由快照（原 Frame）持有。
        unsafe { instance.release_object(self.object.as_ptr()) };
        instance.leave_repr(self.guard);
    }
}

impl<'a> Frame<'a> {
    /// **A-4 P4b-1**：把本帧搬进可恢复快照（`repr_guard` 地址**留在链上**，不摘）。
        fn into_resume(self) -> ReprResume {
        // `Frame` 有 `Drop`（归还引用/摘守卫）⇒ 用 `ManuallyDrop` 手工搬字段，避免提前清理。
        let this = core::mem::ManuallyDrop::new(self);
        // SAFETY: `this` 是已忘掉 Drop 的 Frame；字段按值读出，之后不再使用。
        let scope = unsafe { core::ptr::read(&this._scope) };
        let object = this.object;
        let text = unsafe { core::ptr::read(&this.text) };
        let body = unsafe { core::ptr::read(&this.body) };
        let expecting = this.expecting;
        ReprResume {
            object,
            guard: scope.into_address(),
            text,
            body,
            expecting,
        }
    }

    /// **A-4 P4b-1**：从快照恢复一帧（`ReprScope::adopt` 接手地址链条目，不再 push）。
        fn from_resume(instance: &'a Instance, state: ReprResume) -> Self {
        Frame {
            instance,
            object: state.object,
            _scope: crate::instance::ReprScope::adopt(instance, state.guard),
            text: state.text,
            body: state.body,
            expecting: state.expecting,
        }
    }
}

impl Drop for Frame<'_> {
    fn drop(&mut self) {
        if let Body::List { pending, .. } = &mut self.body {
            if let Some(item) = pending.take() {
                // SAFETY: 这是 `step` 里为本帧加的那一份引用。
                unsafe { self.instance.release_object(item.as_ptr()) };
            }
        }
        // SAFETY: 这是 `make_frame` 里为本帧加的那一份引用。
        unsafe { self.instance.release_object(self.object.as_ptr()) };
        // `scope` 的 `Drop` 随后把地址链条目摘除（RAII）。
    }
}

impl Frame<'_> {
    /// 推进一帧（子元素文本已由 [`Frame::accept`] 回填后才会再调）。
    fn step(&mut self) -> Result<Step, ExecError> {
        match &mut self.body {
            Body::List { index, pending } => {
                debug_assert!(pending.is_none(), "子元素文本未回填就继续推进 list 帧");
                // SAFETY: 帧持有容器引用；类型槽契约 ⇒ 载荷是 `ListObject`。
                let list = unsafe { &*self.object.as_ptr().cast::<ListObject>() };
                // **活体遍历**（与旧实现同口径）：每轮重读长度；元素的 `__repr__` 可能改表。
                if *index >= list.len() {
                    self.text.push(']');
                    return Ok(Step::Done(core::mem::take(&mut self.text)));
                }
                let item = list.item(*index).expect("刚查过长度，下标在范围内");
                // SAFETY: 本帧持一份引用到文本回填（`__repr__` 可能 pop 掉它）。
                unsafe { self.instance.incref_object(item.as_ptr()) };
                *pending = Some(item);
                if *index > 0 {
                    self.text.push_str(", ");
                }
                self.expecting = Expect::Item;
                Ok(Step::NeedChild(item))
            }
            Body::Tuple { index } => {
                // SAFETY: 同上（tuple 载荷）。
                let tuple = unsafe { &*self.object.as_ptr().cast::<TupleObject>() };
                if *index >= tuple.len() {
                    if tuple.len() == 1 {
                        self.text.push(',');
                    }
                    self.text.push(')');
                    return Ok(Step::Done(core::mem::take(&mut self.text)));
                }
                let item = tuple.item(*index).expect("刚查过长度，下标在范围内");
                if *index > 0 {
                    self.text.push_str(", ");
                }
                self.expecting = Expect::Item;
                Ok(Step::NeedChild(item))
            }
            Body::Dict { entries, index, phase } => {
                if *index >= entries.len() {
                    self.text.push('}');
                    return Ok(Step::Done(core::mem::take(&mut self.text)));
                }
                let entry = entries[*index];
                match phase {
                    DictPhase::Key => {
                        if *index > 0 {
                            self.text.push_str(", ");
                        }
                        self.expecting = Expect::DictKey;
                        Ok(Step::NeedChild(entry.0))
                    }
                    DictPhase::Value => {
                        self.text.push_str(": ");
                        self.expecting = Expect::DictValue;
                        Ok(Step::NeedChild(entry.1))
                    }
                }
            }
            Body::Set { items, index, exact_set, .. } => {
                // 空集：旧实现是 `{class_text}()`（守卫先进入、再判空 ⇒ 帧仍然存在）。
                if items.is_empty() {
                    return Ok(Step::Done(core::mem::take(&mut self.text)));
                }
                if *index >= items.len() {
                    self.text.push('}');
                    if !*exact_set {
                        self.text.push(')');
                    }
                    return Ok(Step::Done(core::mem::take(&mut self.text)));
                }
                if *index > 0 {
                    self.text.push_str(", ");
                }
                self.expecting = Expect::Item;
                Ok(Step::NeedChild(items[*index]))
            }
        }
    }

    /// 回填一个子元素的文本（`element_repr` 或子帧的 `Done` 文本）。
    fn accept(&mut self, text: String) {
        match self.expecting {
            Expect::None => return,
            Expect::Item => {
                self.text.push_str(&text);
                match &mut self.body {
                    Body::List { index, pending } => {
                        *index += 1;
                        if let Some(item) = pending.take() {
                            // SAFETY: 与 `step` 里加的那份引用配对。
                            unsafe { self.instance.release_object(item.as_ptr()) };
                        }
                    }
                    Body::Tuple { index } => *index += 1,
                    Body::Set { index, .. } => *index += 1,
                    Body::Dict { .. } => {}
                }
            }
            Expect::DictKey => {
                self.text.push_str(&text);
                if let Body::Dict { phase, .. } = &mut self.body {
                    *phase = DictPhase::Value;
                }
            }
            Expect::DictValue => {
                self.text.push_str(&text);
                if let Body::Dict { index, phase, .. } = &mut self.body {
                    *index += 1;
                    *phase = DictPhase::Key;
                }
            }
        }
        self.expecting = Expect::None;
    }
}

/// 建帧的结果（`Cycle`／`TooDeep` 与旧 `enter_repr` 的三支对应）。
enum NewFrame<'a> {
    Frame(Frame<'a>),
    Cycle,
    TooDeep,
}

/// 建一帧：先进入 `repr_guard`（循环／深度语义与旧实现同一处），再按家族取载荷快照。
fn make_frame<'a>(
    instance: &'a Instance,
    object: NonNull<Header>,
    kind: ContainerKind,
) -> NewFrame<'a> {
    let scope = match instance.enter_repr(object.as_ptr() as usize) {
        crate::instance::ReprEntry::Cycle => return NewFrame::Cycle,
        crate::instance::ReprEntry::TooDeep => return NewFrame::TooDeep,
        crate::instance::ReprEntry::Entered(scope) => scope,
    };
    // SAFETY: 调用方交来的指针是存活对象；这一份引用保证生成期间不被释放。
    unsafe { instance.incref_object(object.as_ptr()) };
    let (text, body) = match kind {
        ContainerKind::List => (String::from("["), Body::List { index: 0, pending: None }),
        ContainerKind::Tuple => (String::from("("), Body::Tuple { index: 0 }),
        ContainerKind::Dict => {
            // SAFETY: 类型槽契约 ⇒ 载荷是 `DictObject`（`mappingproxy` 同构，走同一个槽入口）。
            let dict = unsafe { &*object.as_ptr().cast::<DictObject>() };
            (
                String::from("{"),
                Body::Dict { entries: dict.entries(), index: 0, phase: DictPhase::Key },
            )
        }
        ContainerKind::Set => {
            // SAFETY: 类型槽契约 ⇒ 载荷是 `SetObject`（`set`／`frozenset`／子类同布局）。
            let set = unsafe { &*object.as_ptr().cast::<SetObject>() };
            let items = set.items();
            // SAFETY: 存活对象 ⇒ 头部可读类型。
            let class = unsafe { &*object.as_ptr() }.ty();
            let exact_set = Some(class) == instance.hot_type(HotId::Set);
            let class_text = instance.type_name(class).to_owned();
            let text = if items.is_empty() {
                // 旧实现：空集不看精确性，一律 `{class_text}()`。
                format!("{class_text}()")
            } else if exact_set {
                String::from("{")
            } else if Some(class) == instance.hot_type(HotId::FrozenSet) {
                String::from("frozenset({")
            } else {
                format!("{class_text}({{")
            };
            (text, Body::Set { items, index: 0, exact_set })
        }
    };
    NewFrame::Frame(Frame { instance, object, _scope: scope, text, body, expecting: Expect::None })
}

/// 某个元素能否直接压帧（是内建容器、且 `repr` 仍由内建槽实现）。
///
/// 保守判定：只要存在"用户能改变文本"的通道（用户层 `__repr__`、宿主属性钩子、实例字典里
/// 的同名项、子类换了 repr 槽）就不内联，退回 [`crate::executor::protocol::element_repr`]，
/// 保证协议、异常与副作用与旧实现完全一致。
pub(crate) fn inline_kind(instance: &Instance, object: NonNull<Header>) -> Option<ContainerKind> {
    if instance.is_type_object(object) {
        return None;
    }
    // SAFETY: object 是存活对象。
    let ty = unsafe { object.as_ref() }.ty();
    let list = instance.hot_type(HotId::List)?;
    let tuple = instance.hot_type(HotId::Tuple)?;
    let dict = instance.hot_type(HotId::Dict)?;
    let set = instance.hot_type(HotId::Set)?;
    let frozen = instance.hot_type(HotId::FrozenSet)?;
    // **精确内建容器**（热路径）：类型不可变 ⇒ 不可能有用户覆写／实例字典／宿主钩子。
    if ty == list {
        return Some(ContainerKind::List);
    }
    if ty == tuple {
        return Some(ContainerKind::Tuple);
    }
    if ty == dict {
        return Some(ContainerKind::Dict);
    }
    if ty == set || ty == frozen {
        return Some(ContainerKind::Set);
    }
    // **容器子类**：槽 repr 必须仍是家族槽（`mappingproxy` 这类换了 repr 槽的继承者除外）。
    let (base, kind) = if instance.is_subtype(ty, list) {
        (list, ContainerKind::List)
    } else if instance.is_subtype(ty, tuple) {
        (tuple, ContainerKind::Tuple)
    } else if instance.is_subtype(ty, dict) {
        (dict, ContainerKind::Dict)
    } else if instance.is_subtype(ty, set) {
        (set, ContainerKind::Set)
    } else if instance.is_subtype(ty, frozen) {
        (frozen, ContainerKind::Set)
    } else {
        return None;
    };
    let slot_of = |class: NonNull<crate::TypeObject>| {
        // SAFETY: 类型对象存活。
        unsafe { class.as_ref() }.slots().repr.map(|function| function as usize)
    };
    if slot_of(ty) != slot_of(base) {
        return None;
    }
    // 用户层 `__repr__`（类型字典／MRO 上不是 `object` 的项）⇒ 尊重协议，走原路径。
    if let Some((owner, _)) = instance.type_lookup_owner(ty, "__repr__") {
        if Some(owner) != instance.hot_type(HotId::Object) {
            return None;
        }
    }
    // 宿主对象的属性钩子可能是唯一实现（`AB-73`／`AB-75` 口径）⇒ 走原路径。
    if instance.has_host_object_ops(object) {
        return None;
    }
    // 实例字典里的 `__repr__`：旧路径的 `call_object_method` 会先命中它 ⇒ 不内联，保持旧行为。
    if let Some(mapping) = crate::executor::protocol::instance_attributes(instance, object) {
        if instance.dict_get(mapping, "__repr__").is_some() {
            return None;
        }
    }
    Some(kind)
}

/// **A-4 P4b-1**：可恢复的容器 `repr` worklist（工作栈 = [`Frame`] 栈）。
///
/// 与原先 `container_repr` 的循环逐字节同口径；区别是循环被抽成 [`ReprWorklist::step`]，
/// 可在 `NeedChild`（需要外部元素文本）时 [`pause`](Self::pause) 成快照、之后
/// [`resume`](Self::resume) 继续（P4b-2 用它把用户元素的 `__repr__` 挂起）。
pub(crate) struct ReprWorklist<'a> {
    stack: Vec<Frame<'a>>,
}

/// `ReprWorklist::start` 的结果：正常 worklist 或"根容器已自引用"的循环文本。
pub(crate) enum ReprStart<'a> {
    Worklist(ReprWorklist<'a>),
    Cycle(String),
}

impl<'a> ReprWorklist<'a> {
    /// 建根帧（循环/深度守卫在这里进入；根自引用直接给循环文本）。
    pub(crate) fn start(
        instance: &'a Instance,
        object: NonNull<Header>,
        kind: ContainerKind,
    ) -> Result<ReprStart<'a>, ExecError> {
        match make_frame(instance, object, kind) {
            NewFrame::Frame(frame) => Ok(ReprStart::Worklist(Self { stack: vec![frame] })),
            NewFrame::Cycle => Ok(ReprStart::Cycle(kind.cycle_text().to_owned())),
            NewFrame::TooDeep => Err(instance.repr_recursion_error()),
        }
    }

    /// 推进到"需要外部子元素文本"或"完成"；内联容器在本方法内压栈/回填。
    pub(crate) fn step(&mut self, instance: &'a Instance) -> Result<Step, ExecError> {
        loop {
            let step = self.stack.last_mut().expect("栈里至少有根帧").step()?;
            match step {
                Step::NeedChild(child) => {
                    if let Some(child_kind) = inline_kind(instance, child) {
                        match make_frame(instance, child, child_kind) {
                            NewFrame::Frame(frame) => {
                                self.stack.push(frame);
                                continue;
                            }
                            // 环：子容器已在生成中 ⇒ 直接把循环标记当子文本回填（与旧实现同文本）。
                            NewFrame::Cycle => {
                                let parent = self.stack.last_mut().expect("子帧失败时父帧仍在");
                                parent.accept(child_kind.cycle_text().to_owned());
                                continue;
                            }
                            NewFrame::TooDeep => return Err(instance.repr_recursion_error()),
                        }
                    }
                    return Ok(Step::NeedChild(child));
                }
                Step::Done(text) => {
                    // 先弹出子帧（Drop 释放引用、摘地址链条目），再回填父帧。
                    let _finished = self.stack.pop();
                    match self.stack.last_mut() {
                        Some(parent) => parent.accept(text),
                        None => return Ok(Step::Done(text)),
                    }
                }
            }
        }
    }

    /// 回填一个外部子元素文本。
    pub(crate) fn accept(&mut self, text: String) {
        self.stack
            .last_mut()
            .expect("回填时栈里至少有根帧")
            .accept(text);
    }

    /// 把工作栈搬到可恢复快照（每帧的 `repr_guard` 地址**留在链上**）。
        pub(crate) fn pause(self) -> Vec<ReprResume> {
        self.stack.into_iter().map(Frame::into_resume).collect()
    }

    /// 从快照恢复工作栈（`ReprScope::adopt` 接手地址条目）。
        pub(crate) fn resume(instance: &'a Instance, states: Vec<ReprResume>) -> Self {
        Self {
            stack: states
                .into_iter()
                .map(|state| Frame::from_resume(instance, state))
                .collect(),
        }
    }
}

/// **内建容器 `repr` 的唯一驱动**（四个 `repr` 槽都转到这里）。
///
/// 循环检测／深度守卫走 [`Instance::enter_repr`]（每帧进入、`Drop` 退出）；"太深"⇒ 本函数
/// 返回 [`Instance::repr_recursion_error`] 的可捕获 `RecursionError`，不消耗原生栈。
pub(crate) fn container_repr(
    instance: &Instance,
    object: NonNull<Header>,
    kind: ContainerKind,
) -> Result<String, ExecError> {
    let suspendable = instance
        .current_frame()
        .map(|frame| {
            // SAFETY: 当前帧由执行栈持有，存活。
            let frame = unsafe { &*frame.as_ptr().cast::<crate::frame::Frame>() };
            frame.native_plan_armed()
        })
        .unwrap_or(false);
    let mut worklist = match ReprWorklist::start(instance, object, kind)? {
        ReprStart::Worklist(worklist) => worklist,
        ReprStart::Cycle(text) => return Ok(text),
    };
    loop {
        match worklist.step(instance)? {
            Step::NeedChild(child) => {
                // **A-4 P4b-2**：外层 CALL 是 `repr(容器)`／`str(容器)` ⇒ 元素用户脚本
                // `__repr__` 不再嵌套 `execute`，把 worklist 存进续点后把子帧交驱动。
                if suspendable {
                    if let Some((dunder, this)) =
                        crate::executor::call::repr_script_dunder(instance, child)
                    {
                        let Some(caller) = instance.current_frame() else {
                            return Err(ExecError::Unsupported {
                                opcode: 0,
                                what: "repr worklist 挂起缺少当前帧",
                            });
                        };
                        // SAFETY: caller 是正在执行本次调用的帧，存活。
                        let caller = unsafe { &*caller.as_ptr().cast::<crate::frame::Frame>() };
                        caller.set_native_plan_armed(false);
                        caller.set_native_plan(crate::frame::NativePlan::Repr(worklist.pause()));
                        caller.set_call_completion(crate::frame::CallCompletion::NativeChild);
                        match crate::executor::call::call_callable(
                            instance,
                            dunder,
                            this,
                            Vec::new(),
                            Vec::new(),
                            0,
                        ) {
                            Err(error) => {
                                if !matches!(
                                    error,
                                    ExecError::DeferredScriptCall {
                                        native_child: true,
                                        ..
                                    }
                                ) {
                                    caller.clear_call_completion(instance);
                                    caller.clear_native_plan(instance);
                                }
                                return Err(error);
                            }
                            Ok(value) => {
                                // 非脚本兜底（如生成器函数只造生成器对象）：按元素值处理，
                                // 继续同步 worklist（不把半个子帧留到驱动）。
                                caller.clear_call_completion(instance);
                                let plan = caller.take_native_plan().expect("刚存过");
                                let states = match plan {
                                    crate::frame::NativePlan::Repr(states) => states,
                                    crate::frame::NativePlan::Key(_)
                                    | crate::frame::NativePlan::Sort(_)
                                    | crate::frame::NativePlan::ChainNext { .. }
                                    | crate::frame::NativePlan::Print(_)
                                    | crate::frame::NativePlan::DictUpdate(_) => {
                                        unreachable!("repr path 不会拿到 Key/SortPlan")
                                    }
                                };
                                let text = match repr_value_text(instance, value) {
                                    Ok(text) => text,
                                    Err(error) => {
                                        for state in states {
                                            state.release(instance);
                                        }
                                        return Err(error);
                                    }
                                };
                                worklist = ReprWorklist::resume(instance, states);
                                worklist.accept(text);
                            }
                        }
                        continue;
                    }
                }
                // 非内建容器元素：仍走原 `element_repr`（用户 `__repr__` 协议／D1 预算不变）。
                let text = crate::executor::protocol::element_repr(instance, child)?;
                worklist.accept(text);
            }
            Step::Done(text) => return Ok(text),
        }
    }
}

/// 校验并取出 `__repr__` 返回值文本（str 子类接受；否则参照 TypeError）。
pub(crate) fn repr_value_text(
    instance: &Instance,
    value: NonNull<Header>,
) -> Result<String, ExecError> {
    // SAFETY: value 是调用方交出的新引用，存活。
    let ty = unsafe { value.as_ref() }.ty();
    if !instance.is_subtype(ty, instance.singletons().str_type()) {
        // SAFETY: 类型名由注册表持有。
        let type_name = unsafe { ty.as_ref() }.name();
        // SAFETY: value 归本函数归还。
        unsafe { instance.release_object(value.as_ptr()) };
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("__repr__ returned non-string (type {type_name})"),
        ));
    }
    let text = instance.text_value(value).unwrap_or_default();
    // SAFETY: value 归本函数归还。
    unsafe { instance.release_object(value.as_ptr()) };
    Ok(text)
}

/// **A-4 P4b-2**：从"元素子帧已返回文本"继续 worklist。
///
/// - `Done`：整棵容器 repr 文本（调用方建 str 压回 CALL）；
/// - `NeedChild`：下一段需要**用户脚本 `__repr__`** 的元素 ⇒ 调用方把 `states` 存进续点、
///   置 `CallCompletion::NativeChild` 并调用该 dunder（子帧返回后再进来）。
pub(crate) enum ReprContinuation {
    Done(String),
    NeedChild {
        states: Vec<ReprResume>,
        dunder: NonNull<Header>,
        this: Option<NonNull<Header>>,
    },
}

pub(crate) fn continue_worklist(
    instance: &Instance,
    states: Vec<ReprResume>,
    child_text: String,
) -> Result<ReprContinuation, ExecError> {
    let mut worklist = ReprWorklist::resume(instance, states);
    worklist.accept(child_text);
    loop {
        match worklist.step(instance)? {
            Step::NeedChild(child) => {
                if let Some((dunder, this)) =
                    crate::executor::call::repr_script_dunder(instance, child)
                {
                    return Ok(ReprContinuation::NeedChild {
                        states: worklist.pause(),
                        dunder,
                        this,
                    });
                }
                let text = crate::executor::protocol::element_repr(instance, child)?;
                worklist.accept(text);
            }
            Step::Done(text) => return Ok(ReprContinuation::Done(text)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造 `[[leaf]]`（leaf 是 str），供暂停/恢复测试用。
    fn nested_list(instance: &Instance) -> (NonNull<Header>, NonNull<Header>) {
        let leaf = instance.new_str("leaf");
        let inner = instance.new_list(vec![leaf]);
        let root = instance.new_list(vec![inner]);
        (root, leaf)
    }

    /// **A-4 P4b-1**：`pause` → `resume` 后输出、`repr_guard` 与引用计数都回到同步路径口径。
    #[test]
    fn worklist_pause_resume_roundtrip_keeps_guard_and_refs() {
        let instance = Instance::new();
        let (root, leaf) = nested_list(&instance);
        let root_rc = unsafe { root.as_ref() }.refcount();

        let ReprStart::Worklist(mut worklist) =
            ReprWorklist::start(&instance, root, ContainerKind::List).expect("应当进入 worklist")
        else {
            panic!("根不该是自引用");
        };
        // 内联的内层 list 在 step 内部压栈；leaf 是外部元素 ⇒ NeedChild。
        let Step::NeedChild(child) = worklist.step(&instance).expect("step") else {
            panic!("应当先要 leaf 的文本");
        };
        assert_eq!(child, leaf);
        let paused_guard_len = instance.repr_guard_len();
        assert!(paused_guard_len >= 2, "挂起期间 root＋inner 的守卫都必须保活");

        let states = worklist.pause();
        assert_eq!(instance.repr_guard_len(), paused_guard_len, "pause 不摘守卫");
        let mut resumed = ReprWorklist::resume(&instance, states);
        resumed.accept("'leaf'".to_owned());
        let text = loop {
            match resumed.step(&instance).expect("恢复后 step") {
                Step::Done(text) => break text,
                Step::NeedChild(_) => panic!("不该再要外部元素"),
            }
        };
        assert_eq!(text, "[['leaf']]");
        assert_eq!(instance.repr_guard_len(), 0, "完成后守卫必须摘干净");
        assert_eq!(unsafe { root.as_ref() }.refcount(), root_rc, "容器引用应回到调用方口径");
        // 守卫若泄漏，这个对象再 repr 会被判"循环"⇒ 必须仍是正常文本。
        assert_eq!(
            container_repr(&instance, root, ContainerKind::List).expect("同步 path"),
            "[['leaf']]"
        );
    }

    /// **A-4 P4b-1**：放弃快照（`release`）也要归还容器/pending 引用并摘守卫。
    #[test]
    fn worklist_pause_release_cleans_guards_and_refs() {
        let instance = Instance::new();
        let (root, _leaf) = nested_list(&instance);
        let root_rc = unsafe { root.as_ref() }.refcount();
        let ReprStart::Worklist(mut worklist) =
            ReprWorklist::start(&instance, root, ContainerKind::List).expect("应当进入 worklist")
        else {
            panic!("根不该是自引用");
        };
        let Step::NeedChild(_child) = worklist.step(&instance).expect("step") else {
            panic!("应当先要 leaf 的文本");
        };
        let states = worklist.pause();
        for state in states {
            state.release(&instance);
        }
        assert_eq!(instance.repr_guard_len(), 0);
        assert_eq!(unsafe { root.as_ref() }.refcount(), root_rc);
    }
}
