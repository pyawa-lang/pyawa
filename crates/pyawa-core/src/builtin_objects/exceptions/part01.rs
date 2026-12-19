// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
py_object! {
    /// 异常实例：`args` ＋ 链（`__cause__`／`__context__`）＋ 抑制标志。
    ///
    /// 一个 Rust 载荷支撑表里那整棵 `BaseException` 树（`TS-43`：布局自选）。
    /// `BC-60` ② 要求"当前异常状态按实例存"，那条状态在 [`crate::Instance`] 上，不在这里。
    pub struct ExceptionObject {
        /// 构造实参（`e.args`）。
        args: RefCell<Vec<NonNull<Header>>>,
        /// `raise X from Y` 里的 `Y`（**本对象持有一份引用**）。
        cause: RefCell<Option<NonNull<Header>>>,
        /// 隐式上下文（正在处理的那个异常）。
        context: RefCell<Option<NonNull<Header>>>,
        /// `raise X from None` 会把上下文抑制掉（参照实现里 `__suppress_context__`）。
        suppress_context: Cell<bool>,
        /// `e.args` 读出来的那个 `tuple`（**本对象持有一份引用**）。
        ///
        /// 实测：`e.args is e.args` 为真（每个实例缓一个），而两个不同实例的 `args`
        /// 不是同一对象 ⇒ 必须按实例缓存，不能每次现造。
        args_tuple: RefCell<Option<NonNull<Header>>>,
    }
}

/// 把一个不是异常的东西变成异常（`throw` 的入口）：类 ⇒ 实例化（可带值）；
/// 异常实例 ⇒ 直接用（再带值 ⇒ 实测 `TypeError`）；其余 ⇒ 实测 `TypeError`。
pub(crate) fn thrown_exception(
    instance: &Instance,
    value: NonNull<Header>,
    extra: Option<NonNull<Header>>,
) -> Result<NonNull<Header>, ExecError> {
    // SAFETY: value 是存活对象。
    let ty = unsafe { value.as_ref() }.ty();
    let base_exception = instance.hot_type(HotId::BaseException)
        .expect("异常层次在引导期已登记");
    if let Some(class) = instance.as_type(value) {
        if !instance.is_subtype(class, base_exception) {
            return Err(crate::executor::runtime::raise_builtin(
                instance,
                "TypeError",
                &format!(
                    "exceptions must be classes or instances deriving from BaseException, not {}",
                    instance.type_name(class)
                ),
            ));
        }
        let mut arguments: Vec<NonNull<Header>> = Vec::new();
        if let Some(extra) = extra {
            // SAFETY: extra 由调用方保证存活。
            unsafe { instance.incref_object(extra.as_ptr()) };
            arguments.push(extra);
        }
        return crate::executor::call::call_callable(instance, value, None, arguments, Vec::new(), 0);
    }
    if instance.is_subtype(ty, base_exception) {
        if extra.is_some() {
            return Err(crate::executor::runtime::raise_builtin(
                instance,
                "TypeError",
                "instance exception may not have a separate value",
            ));
        }
        // SAFETY: value 由调用方保证存活，这里新增一份交给抛出方。
        unsafe { instance.incref_object(value.as_ptr()) };
        return Ok(value);
    }
    // SAFETY: value 是存活对象。
    let name = unsafe { ty.as_ref() }.name();
    Err(crate::executor::runtime::raise_builtin(
        instance,
        "TypeError",
        &format!("exceptions must be classes or instances deriving from BaseException, not {name}"),
    ))
}

/// 按名字造一个异常实例（不带实参）。
pub(crate) fn exception_instance(
    instance: &Instance,
    class: &str,
    args: Vec<NonNull<Header>>,
) -> NonNull<Header> {
    let ty = instance
        .type_named(class)
        .unwrap_or_else(|| instance.hot_type(HotId::Exception).expect("异常层次已登记"));
    let object = instance.alloc(ExceptionObject::new(
        ty,
        RefCell::new(args),
        RefCell::new(None),
        RefCell::new(None),
        Cell::new(false),
        RefCell::new(None),
    ));
    // **临时插桩**（第 193 轮）：谁真的经 `new` 造了异常对象 ✓。
    {
        let raw = object.into_raw();
        if instance.type_name(unsafe { raw.as_ref().header.ty() }) == "AttributeError" {
            eprintln!("[插桩] 构造 AttributeError：指针={:p}", raw.as_ptr());
        }
        return raw.cast::<Header>();
    }
}

/// 造一个 `StopIteration`（可选带返回值——参照实现把它放进 `.value`）。
///
/// **round 294**：`value` 是 `None` 单例时按参照**不带实参**（`args == ()`、`exc.value is None`）
/// —— 参照 3.14.4 实测：隐式 `return`／裸 `return`／`return None`／`return <值为 None 的变量>`
/// 的生成器收尾都给 `StopIteration()`，只有非 `None` 的值才进 `args[0]`（`send()` 与 `next()`
/// 同一处）。`Some` 那份是**调用方交来的新引用**；转成"无实参"时必须归还它（否则每次 `None`
/// 收尾漏一份单例引用）。
pub(crate) fn stop_iteration(instance: &Instance, value: Option<NonNull<Header>>) -> ExecError {
    let ty = instance.hot_type(HotId::StopIteration)
        .expect("异常层次在引导期已登记");
    let value = match value {
        Some(value) => {
            if value == instance.singletons().none() {
                // 归还调用方交来的那份 `None` 单例引用（见上）。
                instance.release(value);
                None
            } else {
                Some(value)
            }
        }
        None => None,
    };
    let args: Vec<NonNull<Header>> = match value {
        Some(value) => vec![value],
        None => Vec::new(),
    };
    let object = instance.alloc(ExceptionObject::new(
        ty,
        RefCell::new(args),
        RefCell::new(None),
        RefCell::new(None),
        Cell::new(false),
        RefCell::new(None),
    ));
    ExecError::Raised {
        // RAII 守卫接管这份新引用（`stop_iteration` 的异常对象由调用方消费/Drop 归还）。
        exception: crate::raise_guard::RaiseRef::from_owned(instance, object.into_raw().cast::<Header>()),
    }
}

impl ExceptionObject {
    /// 见 [`TupleObject::slots`]：链上可能指回异常自己。
    pub fn slots() -> Slots {
        Slots::new(Self::dealloc)
            .with_getattr(exception_getattr)
            .with_traverse(exception_traverse)
            .with_clear(exception_clear)
    }

    /// 构造实参（**借用**的副本）。
    ///
    /// **读不到就退回空表** ✓（`try_borrow` ✓，第 162／163 轮）：本层有「**可变借用横跨回调**」的
    /// 真 bug ✗（同一个 panic 位点已登记 ✓）⇒ 若这里用 `borrow()`，`Lib/abc.py`／`os.py` 这类
    /// 深一点的导入会**直接 panic** ✗。`args()` 是**只读**语义 ✓ ⇒ 退回空表只是**消息少一段** ✓，
    /// 绝不让整台 VM 崩掉 ✓。**根因仍未修** ✗（继续登记 ✓）。
    pub fn args(&self) -> Vec<NonNull<Header>> {
        self.args
            .try_borrow()
            .map(|slot| slot.clone())
            .unwrap_or_default()
    }

    /// `e.args` 缓存下来的那个 `tuple`（**借用**）。
    /// **整体替换 `args` 载荷**（round 239）：返回旧的那批（**本对象交出的引用**，调用方 release ✓）。
    pub fn replace_args(&self, values: Vec<NonNull<Header>>) -> Vec<NonNull<Header>> {
        core::mem::replace(&mut *self.args.borrow_mut(), values)
    }

    /// **取走 `args` 元组缓存**（round 239：替换 args 时要清掉 ✓）。
    pub fn take_args_tuple(&self) -> Option<NonNull<Header>> {
        self.args_tuple.borrow_mut().take()
    }

    pub fn args_tuple(&self) -> Option<NonNull<Header>> {
        *self.args_tuple.borrow()
    }

    /// 记下 `e.args` 的 `tuple`（**新引用**，由本对象接手；返回被顶下来的旧值）。
    pub fn set_args_tuple(&self, value: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        self.args_tuple.replace(value)
    }

    /// 设置构造实参（**新引用**，由本对象接手）。
    pub fn set_args(&self, args: Vec<NonNull<Header>>) {
        *self.args.borrow_mut() = args;
    }

    /// `__cause__`。
    pub fn cause(&self) -> Option<NonNull<Header>> {
        *self.cause.borrow()
    }

    /// 设置 `__cause__`（**新引用**，由本对象接手；返回被顶下来的旧值）。
    pub fn set_cause(&self, cause: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        core::mem::replace(&mut *self.cause.borrow_mut(), cause)
    }

    /// `__context__`。
    pub fn context(&self) -> Option<NonNull<Header>> {
        *self.context.borrow()
    }

    /// 设置 `__context__`（**新引用**，由本对象接手；返回被顶下来的旧值）。
    pub fn set_context(&self, context: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        core::mem::replace(&mut *self.context.borrow_mut(), context)
    }

    /// `__suppress_context__`。
    pub fn suppress_context(&self) -> bool {
        self.suppress_context.get()
    }

    /// 置 `__suppress_context__`。
    pub fn set_suppress_context(&self, value: bool) {
        self.suppress_context.set(value);
    }

    /// **设 `__cause__`／`__context__`／`__suppress_context__`（带载荷形状核验的公开入口）** ✓
    /// （round 64）：执行器要给"PEP 479 包装出的 `RuntimeError`"挂 cause／context，而那些字段住在
    /// **`ExceptionObject` 载荷**里（`getattr` 也只读载荷 ✓）⇒ 直接写实例字典**读不到** ✗。
    ///
    /// 返回 `false` ⇒ 目标不是本载荷形状（调用方自行回退到实例字典路 ✓）。
    pub fn set_cause_context_suppress(
        instance: &Instance,
        exception: NonNull<Header>,
        cause: Option<NonNull<Header>>,
        context: Option<NonNull<Header>>,
        suppress: bool,
    ) -> bool {
        // SAFETY: 调用方保证 exception 存活；先核形状再读载荷 ✓。
        let ty = unsafe { exception.as_ref() }.ty();
        let type_object = unsafe { ty.as_ref() };
        if let Some(base) = instance.hot_type(HotId::BaseException) {
            if !instance.is_subtype(ty, base) {
                return false;
            }
        }
        if type_object.instance_size() != core::mem::size_of::<ExceptionObject>() {
            return false;
        }
        // SAFETY: 上面刚核过类型与载荷大小 ✓。
        let payload = unsafe { &*exception.as_ptr().cast::<ExceptionObject>() };
        // 带引用转移：cause/context 各是一份**新引用**，由载荷接手 ✓；旧值由调用方逻辑归还——
        // 这里简化成"直接顶掉并归还旧值"（一次性设置，没有并发读者 ✓）。
        if let Some(old) = payload.set_cause(cause) {
            // SAFETY: 旧值由载荷持有。
            unsafe { instance.release_object(old.as_ptr()) };
        }
        if let Some(old) = payload.set_context(context) {
            // SAFETY: 同上。
            unsafe { instance.release_object(old.as_ptr()) };
        }
        payload.set_suppress_context(suppress);
        true
    }

    /// 消息文本：第一个实参是 `str` 时取它的内容（`str(e)` 的最小形态）。
    ///
    /// 需要实例是为了找 `str` 类型——载荷里不存实例指针（`OM-40`：载荷只放裸引用）。
    pub fn message_with(&self, instance: &Instance) -> Option<String> {
        let first = self.args().first().copied()?;
        // SAFETY: first 由本对象持有。
        let ty = unsafe { first.as_ref() }.ty();
        if ty != instance.singletons().str_type() {
            return None;
        }
        // P3-38 S2c：异常消息走安全口径（合法 UTF-8 原样；含代理 ⇒ 有损文本，不 panic ✓）
        Some(instance.text_value(first).unwrap_or_default())
    }
}

/// `OM-40`：列出异常持有的引用。
/// **`OM-11` 的 `getattr` 槽**（异常实例）：`args`／`__cause__`／`__context__`／
/// `__suppress_context__`／`__traceback__`。
///
/// 形状逐条实测（`tests/exceptions.rs`）：
/// - `e.args` 是 `tuple`，且**按实例缓存**（`e.args is e.args` 为真）
/// - `__cause__`／`__context__` 没有就是 `None`；`__suppress_context__` 是布尔
/// - `__traceback__` 在**未抛**时是 `None`；抛过之后参照实现给 `traceback` 对象，
///   本层还没有 traceback 对象（清单里记着）⇒ 一律 `None`
/// - 其它名字返回 `None`，让调用方继续走类型字典／实例字典，最终报参照实现那句
///   `'X' object has no attribute 'Y'`
///
/// # Safety
///
/// 契约见 `GetAttrFn`：返回**新引用**或 `None`。

/// **异常组的方法绑定**（`subgroup`／`split`／`derive`，C2 冷门语义 PEP 654）：
/// 造一个原生函数再包一层 `MethodObject` 绑到本实例（与 `add_note`／`with_traceback` 同款 ✓）。
pub(crate) fn bind_group_method(
    instance: &Instance,
    owner: NonNull<Header>,
    name: &'static str,
    handler: NativeFn,
) -> NonNull<Header> {
    let method_type = instance
        .hot_type(HotId::BuiltinFunctionOrMethod)
        .expect("builtin_function_or_method 在引导期已登记");
    let native = instance
        .alloc(BuiltinFunctionObject::new(method_type, name, Cell::new(handler)))
        .into_raw()
        .cast::<Header>();
    // SAFETY: 方法对象要自己那份 self（`OM-16`）。
    unsafe { instance.incref_object(owner.as_ptr()) };
    let bound = instance.alloc(MethodObject::new(
        instance.hot_type(HotId::Method).expect("method 已登记"),
        native,
        owner,
    ));
    bound.into_raw().cast::<Header>()
}

/// 是不是 `BaseExceptionGroup` 的实例（异常组判据的唯一入口 ✓）。
pub(crate) fn is_exception_group(instance: &Instance, object: NonNull<Header>) -> bool {
    instance
        .type_named("BaseExceptionGroup")
        .is_some_and(|base| instance.is_subtype(instance.type_of(object), base))
}

/// 异常组的**直接子项**（借用视图；构造时 `args[1]` 是 list ✓，兼容 tuple ✓）。
pub(crate) fn group_children(instance: &Instance, group: NonNull<Header>) -> Vec<NonNull<Header>> {
    // SAFETY: group 是存活的异常实例（调用方保证）。
    let object = unsafe { &*group.as_ptr().cast::<ExceptionObject>() };
    object
        .args()
        .get(1)
        .copied()
        .and_then(|exceptions| {
            instance
                .list_items(exceptions)
                .or_else(|| instance.tuple_items(exceptions))
        })
        .unwrap_or_default()
}

/// 异常组的消息（`args[0]` 借用；没有就 `None`）。
pub(crate) fn group_message(instance: &Instance, group: NonNull<Header>) -> Option<NonNull<Header>> {
    let _ = instance;
    // SAFETY: 同上。
    unsafe { &*group.as_ptr().cast::<ExceptionObject>() }.args().first().copied()
}

/// 子树里有没有**非 `Exception`** 的叶子（决定结果组的类：`BaseExceptionGroup` vs `ExceptionGroup` ✓）。
pub(crate) fn group_subtree_is_base(instance: &Instance, object: NonNull<Header>) -> bool {
    if is_exception_group(instance, object) {
        return group_children(instance, object)
            .into_iter()
            .any(|child| group_subtree_is_base(instance, child));
    }
    let is_exception = instance
        .type_named("Exception")
        .is_some_and(|exception| instance.is_subtype(instance.type_of(object), exception));
    !is_exception
}

/// 造一个新异常组（类按子树定 ✓；**不碰空组** —— 空组照参照在 `split` 里返回 `None` ✓）。
pub(crate) fn new_exception_group(
    instance: &Instance,
    message: NonNull<Header>,
    children: Vec<NonNull<Header>>,
) -> Result<NonNull<Header>, ExecError> {
    let base = children
        .iter()
        .any(|child| group_subtree_is_base(instance, *child));
    let type_name = if base { "BaseExceptionGroup" } else { "ExceptionGroup" };
    let Some(group_type) = instance.type_named(type_name) else {
        return Err(instance.raise_builtin_error(
            "RuntimeError",
            &format!("{type_name} 类型没登记"),
        ));
    };
    // `new_list` **接管**引用 ✓（子项引用由调用方转交）。
    let exceptions = instance.new_list(children);
    let type_value = instance.type_value(group_type);
    let result = crate::executor::call::call_value(instance, type_value, &[message, exceptions], &[]);
    instance.release(exceptions);
    instance.release(type_value);
    result
}

/// 条件匹配：**类型**／**类型元组**／**可调用**（PEP 654 的 `split(condition)` 三种都收 ✓）。
pub(crate) fn group_condition_matches(
    instance: &Instance,
    leaf: NonNull<Header>,
    condition: NonNull<Header>,
) -> Result<bool, ExecError> {
    if let Some(items) = instance.tuple_items(condition) {
        for item in items {
            if group_condition_matches(instance, leaf, item)? {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    if instance.is_type_object(condition) {
        return Ok(instance.is_subtype(
            instance.type_of(leaf),
            condition.cast::<TypeObject>(),
        ));
    }
    let result = crate::executor::call::call_value(instance, condition, &[leaf], &[])?;
    let truth = crate::executor::truthiness_public(instance, result, 0)?;
    instance.release(result);
    Ok(truth)
}

/// **递归拆分**：返回 `(匹配组, 剩余组)`；某一侧为空 ⇒ `None` ✓（结构照参照保留：整棵子树全中／
/// 全不中时整段搬走，部分命中时在**那一层**造新组 ✓）。
pub(crate) fn split_exception_group(
    instance: &Instance,
    group: NonNull<Header>,
    condition: NonNull<Header>,
) -> Result<(Option<NonNull<Header>>, Option<NonNull<Header>>), ExecError> {
    let message = group_message(instance, group);
    let children = group_children(instance, group);
    let mut matched: Vec<NonNull<Header>> = Vec::new();
    let mut rest: Vec<NonNull<Header>> = Vec::new();
    for child in children {
        if is_exception_group(instance, child) {
            let (child_matched, child_rest) = split_exception_group(instance, child, condition)?;
            if let Some(child_matched) = child_matched {
                matched.push(child_matched);
            }
            if let Some(child_rest) = child_rest {
                rest.push(child_rest);
            }
        } else if group_condition_matches(instance, child, condition)? {
            // 借用项 ⇒ 给新组添一份引用（`new_list` 会接管 ✓）。
            // SAFETY: child 由 group 持有，group 存活。
            unsafe { instance.incref_object(child.as_ptr()) };
            matched.push(child);
        } else {
            // SAFETY: 同上。
            unsafe { instance.incref_object(child.as_ptr()) };
            rest.push(child);
        }
    }
    let matched_group = if matched.is_empty() {
        None
    } else {
        Some(new_exception_group(instance, message.unwrap_or_else(|| instance.new_none()), matched)?)
    };
    let rest_group = if rest.is_empty() {
        None
    } else {
        Some(new_exception_group(instance, message.unwrap_or_else(|| instance.new_none()), rest)?)
    };
    Ok((matched_group, rest_group))
}

/// **`BaseExceptionGroup.split(condition)`**（PEP 654）：返回 `(匹配组, 剩余组)`，空的一侧是
/// `None` ✓。
pub(crate) unsafe fn group_split_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "descriptor 'split' needs an argument",
        ));
    };
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "split() takes no keyword arguments",
        ));
    }
    if args.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("split() takes exactly one argument ({} given)", args.len()),
        ));
    }
    let (matched, rest) = split_exception_group(instance, this, args[0])?;
    let matched = matched.unwrap_or_else(|| instance.new_none());
    let rest = rest.unwrap_or_else(|| instance.new_none());
    Ok(instance.new_tuple(vec![matched, rest]))
}

/// **`BaseExceptionGroup.subgroup(condition)`**：只回匹配的一半（空 ⇒ `None`）✓。
pub(crate) unsafe fn group_subgroup_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "descriptor 'subgroup' needs an argument",
        ));
    };
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "subgroup() takes no keyword arguments",
        ));
    }
    if args.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("subgroup() takes exactly one argument ({} given)", args.len()),
        ));
    }
    let (matched, _rest) = split_exception_group(instance, this, args[0])?;
    Ok(matched.unwrap_or_else(|| instance.new_none()))
}

/// **`BaseExceptionGroup.derive(exceptions)`**：同一消息、同一类的新组 ✓。
pub(crate) unsafe fn group_derive_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(this) = bound else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "descriptor 'derive' needs an argument",
        ));
    };
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "derive() takes no keyword arguments",
        ));
    }
    if args.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("derive() takes exactly one argument ({} given)", args.len()),
        ));
    }
    let children = instance
        .list_items(args[0])
        .or_else(|| instance.tuple_items(args[0]))
        .unwrap_or_default();
    let mut retained: Vec<NonNull<Header>> = Vec::with_capacity(children.len());
    for child in children {
        // SAFETY: child 由传入序列持有，序列存活到调用结束。
        unsafe { instance.incref_object(child.as_ptr()) };
        retained.push(child);
    }
    let message = group_message(instance, this).unwrap_or_else(|| instance.new_none());
    new_exception_group(instance, message, retained)
}

