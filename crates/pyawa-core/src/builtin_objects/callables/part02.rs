// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`weakref.ref` 的目标**（借用视图；不是弱引用 ⇒ `None`）。
///
/// 给 stdlib 的 `hash`／`values_equal` 用（`P3-41` round 40：弱引用按**目标**比／哈希 ✓）——
/// stdlib 禁 `unsafe` ⇒ 载荷的读取留在 core 这一处 ✓。
pub fn weakref_target(
    instance: &Instance,
    object: NonNull<Header>,
) -> Option<NonNull<Header>> {
    weakref_state(instance, object).flatten()
}

/// **弱引用的哈希缓存状态**（round 59）：`None` ⇒ 不是弱引用；`Some(None)` ⇒ 还没算过；
/// `Some(Some(hash))` ⇒ 算过（目标死后仍可用 ✓）。
pub fn weakref_hash_state(
    instance: &Instance,
    object: NonNull<Header>,
) -> Option<Option<i64>> {
    let base = instance.hot_type(HotId::WeakRef)?;
    if !instance.is_subtype(instance.type_of(object), base) {
        return None;
    }
    // SAFETY: 类型身份刚确认（弱引用载荷是 `WeakRefObject`）。
    Some(unsafe { &*object.as_ptr().cast::<WeakRefObject>() }.hash.get())
}

/// 记下弱引用的哈希（round 59）。
pub fn weakref_store_hash(instance: &Instance, object: NonNull<Header>, value: i64) {
    let Some(base) = instance.hot_type(HotId::WeakRef) else {
        return;
    };
    if !instance.is_subtype(instance.type_of(object), base) {
        return;
    }
    // SAFETY: 类型身份刚确认。
    unsafe { &*object.as_ptr().cast::<WeakRefObject>() }
        .hash
        .set(Some(value));
}

/// 字典键哈希缓存状态（`None` ⇒ 不是弱引用；`Some(None)` ⇒ 没算过 ✓）。
pub fn weakref_key_hash_state(
    instance: &Instance,
    object: NonNull<Header>,
) -> Option<Option<u64>> {
    let base = instance.hot_type(HotId::WeakRef)?;
    if !instance.is_subtype(instance.type_of(object), base) {
        return None;
    }
    // SAFETY: 类型身份刚确认。
    Some(unsafe { &*object.as_ptr().cast::<WeakRefObject>() }.key_hash.get())
}

/// 记下字典键哈希缓存 ✓。
pub fn weakref_store_key_hash(instance: &Instance, object: NonNull<Header>, value: u64) {
    let Some(base) = instance.hot_type(HotId::WeakRef) else {
        return;
    };
    if !instance.is_subtype(instance.type_of(object), base) {
        return;
    }
    // SAFETY: 类型身份刚确认。
    unsafe { &*object.as_ptr().cast::<WeakRefObject>() }
        .key_hash
        .set(Some(value));
}

/// **弱引用状态**（round 59）：`None` ⇒ 不是弱引用；`Some(None)` ⇒ 是弱引用但**目标已释放**；
/// `Some(Some(target))` ⇒ 活着 ✓。给 `values_equal`／`hash` 用来区分"死引用"。
pub fn weakref_state(
    instance: &Instance,
    object: NonNull<Header>,
) -> Option<Option<NonNull<Header>>> {
    let base = instance.hot_type(HotId::WeakRef)?;
    if !instance.is_subtype(instance.type_of(object), base) {
        return None;
    }
    // SAFETY: 类型身份刚确认（弱引用载荷是 `WeakRefObject`）。
    Some(unsafe { &*object.as_ptr().cast::<WeakRefObject>() }.target())
}

pub(crate) unsafe fn weakref_traverse(ptr: *mut Header, visit: &mut dyn FnMut(*mut Header)) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<WeakRefObject>() };
    // **目标不算引用**（真弱引用 ✓）——只遍历回调 ✓。
    if let Some(callback) = object.callback() {
        visit(callback.as_ptr());
    }
}

pub(crate) unsafe fn weakref_clear(ptr: *mut Header, instance: &Instance) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<WeakRefObject>() };
    if let Some(callback) = object.take_callback() {
        // SAFETY: 这一份引用由本对象持有。
        unsafe { instance.release_object(callback.as_ptr()) };
    }
}

/// **调用 `ref(x)`** ✓：给回目标本身 ✓（强引用 ⇒ 一定还在 ✓；真正弱语义随后补 ✗）。
pub(crate) unsafe fn weakref_call(
    ptr: *mut Header,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
    instance: &Instance,
) -> Result<NonNull<Header>, crate::ExecError> {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<WeakRefObject>() };
    match object.target() {
        Some(target) => Ok(instance.retain(target)),
        None => Ok(instance.new_none()),
    }
}

/// 造一个 `ref`（`_weakref` 模组的 `ref` ✓）：接 1 或 2 个实参 ✓（回调**忽略** ✗，已登记 ✓）。
/// **调用元类型**（第 183 轮重放）：`type(x)` ⇒ 取类型 ✓；无参 ⇒ 参照原话报错 ✓。
///
/// **重要** ✓：调用**一个类**时（`C(...)` ✓），`bound` 是那个**类对象** ✓ ⇒ 这时**不能**走这里 ✗，
/// 得交回**正常的实例化路径** ✓（元类型一旦挂了 call 槽，就会**接管**所有"调用类"的场合 ✓）。
/// `dict.fromkeys(iterable, value=None)`（第 184 轮：**真实实现** ✓，替掉第 182 轮的占位 ✗）。
///
/// 支持的**可迭代对象**：`list`／`tuple`／`set`／`frozenset`／`dict`（取键 ✓）。
/// **尚未接线** ✗：字符串（要字符对象 ✓）、生成器／迭代器（要走迭代协议 ✓）⇒ 如实报未接线 ✓。
// **`safe fn`** ✓（第 184 轮：stdlib 有 `#![forbid(unsafe_code)]` ✗ ⇒ 跨 crate 的面必须是安全的 ✓；
// 它自己的内部照旧用 `unsafe {}` 分块 ✓）。


pub unsafe fn type_call(
    _ptr: *mut Header,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
    instance: &Instance,
) -> Result<NonNull<Header>, crate::ExecError> {
    if bound.is_some() {
        return Err(crate::ExecError::Unsupported {
            opcode: 0,
            what: "type_call：绑定形态（调用类）应交回实例化路径 —— 本槽不该被走到",
        });
    }
    match args.len() {
        1 => Ok(instance.retain(instance.type_of(args[0]).cast())),
        0 => Err(instance.raise_builtin_error(
            "TypeError",
            "cannot create 'type' instances",
        )),
        // **三参形态**（`type(name, bases, ns)` ✓，第 512 轮接线 ✗）：直接交给 `type_new_native` ✓
        // （类创建那一处真相 ✓；`__prepare__`／元类／`build_class_from_parts` 都不重复实现 ✓）。
        // 队列依据：`tools/next_work.py` 显示 `functools`／`contextlib`／`_threading_local`／`threading`
        // 都被这条"随后补"挡住 ✓。
        3 => crate::builtin_objects::type_new_native(instance, None, args, &[]),
        _ => Err(crate::ExecError::Unsupported {
            opcode: 0,
            what: "type(...)：只接 1 参（取类型）与 3 参（建类）",
        }),
    }
}

/// 造一个 `ref`（`_weakref` 模组的 `ref` ✓）：接 1 或 2 个实参 ✓（回调**忽略** ✗，已登记 ✓）。
///
/// **`class` 用调用方请求的类** ✓（task-7）：`class KeyedRef(weakref.ref)` 的 `__new__` 要造出
/// **子类**实例 ✓（载荷是同一个 `WeakRefObject` ✓ —— `classes.rs` 的"内建布局族"把 `weakref`
/// 纳入了 ⇒ 子类沿用同一布局 ✓）；先前**硬编码**成 `weakref` 类型 ✗ ⇒ 子类实例的 `type()`
/// 与 `isinstance()` 都会错 ✗。
pub unsafe fn weakref_new(
    class: NonNull<crate::TypeObject>,
    args: &[NonNull<Header>],
    instance: &Instance,
) -> Result<NonNull<Header>, crate::ExecError> {
    let Some(target) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "ref expected at least 1 argument, got 0",
        ));
    };
    // **能不能建弱引用**（round 59）：照参照报 `cannot create weak reference to 'X' object` ✓。
    if !instance.is_weakrefable(target) {
        let name = instance.type_name(instance.type_of(target)).to_owned();
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("cannot create weak reference to '{name}' object"),
        ));
    }
    // 回调（可选；`None` 等价于没有 ✓）：**持有强引用** ✓。
    let callback = args
        .get(1)
        .copied()
        .filter(|value| *value != instance.singletons().none());
    if let Some(callback) = callback {
        instance.retain(callback);
    }
    // SAFETY: `class` 由注册表持有；目标不持引用（真弱引用 ✓）。
    let object = instance
        .alloc_payload(WeakRefObject::new(
            class,
            WeakTarget::new(target),
            RefCell::new(callback),
            Cell::new(None),
            Cell::new(None),
        ))
        .cast::<Header>();
    // 登记到目标名下（**不持有**弱引用本体 ✓）。
    instance.register_weakref(target, object);
    Ok(object)
}

/// **`weakref.__new__(cls, ob, callback=None)`**（task-7）：`ref.__new__` 在参照里是 weakref 类型
/// **自己的** `tp_new` ✓ —— Python 子类（`class KeyedRef(weakref.ref)`）靠它拿到**请求的子类**
/// 与目标（`weakref.ref.__new__(type, ob, callback)` ✓）。
///
/// 派发形态与 [`data_new_native`](crate::builtin_objects::constructors::data_new_native) 一致 ✓：
/// 属性通道可能把**拥有者类型**放进 `bound` ✓，构造分派的 `__new__` 覆写支则把 `cls` 放进
/// `args[0]` ✓ —— 两种都要认 ✓（纯 `weakref` 自己的实例化还会走 `new` 槽 ✓，本函数只负责
/// "在类型对象上取到 `__new__` 再调用"这条 ✓）。
pub unsafe fn weakref_dunder_new(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let (class_header, rest) = match (bound, args.split_first()) {
        (Some(this), Some((first, _remaining)))
            if instance.is_type_object(this) && !instance.is_type_object(*first) =>
        {
            (this, args)
        }
        (Some(this), None) if instance.is_type_object(this) => (this, &[][..]),
        (_, Some((first, remaining))) => (*first, remaining),
        (Some(this), None) => (this, &[][..]),
        (None, None) => {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "ref.__new__(): not enough arguments",
            ))
        }
    };
    let Some(class) = instance.as_type(class_header) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "ref.__new__(X): X is not a type object",
        ));
    };
    // SAFETY: 槽位/实参都是借用视图，契约同 [`weakref_new`]。
    unsafe { weakref_new(class, rest, instance) }
}

py_object! {
    /// **`property`**（第 161 轮）：与 `classmethod`／`staticmethod` 同一模式 ✓。
    ///
    /// **已接线**：类型对象 ＋ `property(fget)` 构造 ✓（`Lib/abc.py` 的 `class abstractproperty(property)` 要它 ✓）。
    /// **未接线** ✗：`fset`／`fdel`／`doc`（本层只存 `fget` ✓）与**描述符协议**（`__get__` ✓）⇒ 真正当装饰器用还不行 ✓。
    pub struct PropertyObject {
        /// `fget`（**本对象持有一份引用**）。
        fget: NonNull<Header>,
        /// `fset`（第 186 轮：`setter` 要它 ✓；没有就是 `None` 单例 ✓）。
        fset: NonNull<Header>,
        /// `fdel`（同上 ✓）。
        fdel: NonNull<Header>,
    }
}

impl PropertyObject {
    /// 见 [`TupleObject::slots`]。
    pub fn slots() -> Slots {
        Slots::new(Self::dealloc)
            .with_traverse(property_traverse)
            .with_clear(property_clear)
    }

    /// `fget`（**借用**）。
    pub fn fget(&self) -> NonNull<Header> {
        self.fget
    }

    /// `fset`（**借用**）。
    pub fn fset(&self) -> NonNull<Header> {
        self.fset
    }

    /// `fdel`（**借用**）。
    pub fn fdel(&self) -> NonNull<Header> {
        self.fdel
    }
}

// **手写** ✓（第 158／160／161 轮的教训 ✓：机械改名会留下错误强转 ✗，GC 静态检查只查结构 ✓ 查不出 ✓）。

/// `property.getter`／`setter`／`deleter` 的**目标**（第 186 轮）：各返回**新** property ✓。
#[derive(Clone, Copy)]
pub(crate) enum PropertySlot {
    Getter,
    Setter,
    Deleter,
}

/// 取绑定的 property（方法契约保证有 ✓）。
pub(crate) fn bound_property(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
) -> Result<NonNull<Header>, crate::ExecError> {
    bound.ok_or_else(|| instance.raise_builtin_error("TypeError", "descriptor needs an argument"))
}

py_object! {
    /// **`staticmethod`**（第 161 轮）：与 `classmethod` 同一模式 ✓（包一个可调用对象 ✓）。
    ///
    /// **已接线**：类型对象 ＋ `staticmethod(f)` 构造 ✓（`Lib/abc.py` 的 `class abstractstaticmethod(staticmethod)` 要它 ✓）。
    /// **未接线** ✗：描述符协议（`__get__` ✓）⇒ 包好的函数还**不能真正绑定** ✓（如实登记 ✓）。
    pub struct StaticMethodObject {
        /// 被包起来的可调用对象（**本对象持有一份引用**）。
        function: NonNull<Header>,
    }
}

impl StaticMethodObject {
    /// 见 [`TupleObject::slots`]。
    pub fn slots() -> Slots {
        Slots::new(Self::dealloc)
            .with_traverse(staticmethod_traverse)
            .with_clear(staticmethod_clear)
            // **`repr` 形照参照** ✓（task-22：`<staticmethod(<function …>)>` ✓）。
            .with_repr(staticmethod_repr)
            // **实例可直接调用** ✓（task-22 附带；参照 3.10+ ✓：`staticmethod(f)(*a) == f(*a)` ✓）。
            .with_call(staticmethod_call)
    }

    /// 被包起来的对象（**借用**）。
    pub fn function(&self) -> NonNull<Header> {
        self.function
    }
}

// **手写** ✓（第 158／160／161 轮的教训 ✓：机械改名会留下错误强转 ✗，而 GC 静态检查**只查结构** ✓ 查不出 ✓）。
pub(crate) unsafe fn staticmethod_traverse(ptr: *mut Header, visit: &mut dyn FnMut(*mut Header)) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<StaticMethodObject>() };
    visit(object.function().as_ptr());
}

pub(crate) unsafe fn staticmethod_clear(ptr: *mut Header, instance: &Instance) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<StaticMethodObject>() };
    // SAFETY: 这一份引用由本对象持有。
    unsafe { instance.release_object(object.function().as_ptr()) };
}

pub unsafe fn staticmethod_new(
    class: NonNull<crate::TypeObject>,
    args: &[NonNull<Header>],
    instance: &Instance,
) -> Result<NonNull<Header>, crate::ExecError> {
    // **无参也合法** ✓（第 186 轮实测：参照的 `staticmethod()` 默认 `f=None` ✓ ——
    // `Lib/importlib/_bootstrap.py` 正是这么用的 ✓）。
    let function = match args.first() {
        Some(given) => *given,
        None => instance.singletons().none(),
    };
    instance.retain(function);
    // **用调用方给的那个类** ✓（`P3-17` 修 ✗）：`class X(staticmethod)` 的子类实例必须带着
    // **自己的类型**（参照 `type(X(f)) is X` ✓）；先前这里硬取 `type_named("staticmethod")` ✗
    // ⇒ 子类实例会报成基类类型 ✗（布局已由 `classes.rs` 的 AB-58 表沿用 ✓）。
    let ty = class;
    // **走宏生成的 `new`** ✓（它接收字段作参数 ✓）：这样既符合规范 ✓，也消掉「never used」警告 ✓
    //（第 158 轮的教训 ✓：直接写字面量会绕过它 ✗）。
    Ok(instance
        .alloc_payload(StaticMethodObject::new(ty, function))
        .cast::<Header>())
}

pub(crate) unsafe fn classmethod_traverse(ptr: *mut Header, visit: &mut dyn FnMut(*mut Header)) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    // **一律手写** ✓（第 158／160 轮的教训 ✓：机械改名会留下错误强转 ✗，GC 静态检查查不出 ✓）。
    let object = unsafe { &*ptr.cast::<ClassMethodObject>() };
    visit(object.function().as_ptr());
}

pub(crate) unsafe fn classmethod_clear(ptr: *mut Header, instance: &Instance) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<ClassMethodObject>() };
    // SAFETY: 这一份引用由本对象持有。
    unsafe { instance.release_object(object.function().as_ptr()) };
}

impl MethodObject {
    /// 见 [`TupleObject::slots`]。
    pub fn slots() -> Slots {
        Slots::new(Self::dealloc)
            .with_traverse(method_traverse)
            .with_clear(method_clear)
    }

    /// 函数（**借用**）。
    pub fn function(&self) -> NonNull<Header> {
        self.function
    }

    /// 绑定的实例（**借用**）。
    pub fn this(&self) -> NonNull<Header> {
        self.this
    }
}

/// `OM-40`：列出绑定方法持有的引用。
pub(crate) unsafe fn method_traverse(ptr: *mut Header, visit: &mut dyn FnMut(*mut Header)) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<MethodObject>() };
    visit(object.function().as_ptr());
    visit(object.this().as_ptr());
}

/// `OM-40`／`OM-20` ②：交出两份引用。
pub(crate) unsafe fn method_clear(ptr: *mut Header, instance: &Instance) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<MethodObject>() };
    // SAFETY: 这两份引用由本对象持有。
    unsafe {
        instance.release_object(object.function().as_ptr());
        instance.release_object(object.this().as_ptr());
    }
}

impl AttributeObject {
    /// 见 [`TupleObject::slots`]：属性字典里的值可能指回对象自己。
    ///
    /// 终结器按 **`TS-44`** 走**属性通道**找 `__del__`（`OM-20` ①）——用户类的实例走这条。
    pub fn slots() -> Slots {
        Slots::new(Self::dealloc)
            .with_traverse(attribute_traverse)
            .with_clear(attribute_clear)
            .with_finalize(python_level_finalize)
    }

    /// 属性字典（**借用**；还没建就是 `None`）。
    pub fn attributes(&self) -> Option<NonNull<Header>> {
        *self.attributes.borrow()
    }

    /// 设置属性字典（**新引用**，由本对象接手；返回被顶下来的旧值）。
    pub fn set_attributes(&self, mapping: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        // **探针**（第 189 轮，`PYAWA_SETATTR_DEBUG=1`）：谁把"非普通 dict"（如类命名空间 `EnumDict`）
        // 放进某个对象的**内联属性字典** ✓ —— 盯**类型**（不盯地址 ✓，第 118 轮盯地址失败过 ✓）。
        if crate::diag::flag_site!("PYAWA_SETATTR_DEBUG") {
            if let Some(mapping) = mapping {
                // SAFETY: mapping 由调用方保证存活。
                // SAFETY: mapping 由调用方保证存活；它的 ty 由注册表持有。
                let name = unsafe { (&*mapping.as_ptr()).ty().as_ref() }.name().to_owned();
                if name != "dict" {
                    eprintln!("[setattr] 属性字典 ← 类型={name}\n{}", std::backtrace::Backtrace::force_capture());
                }
            }
        }
        if crate::diag::flag_site!("PYAWA_SETDICT_DEBUG") {
            if let Some(mapping) = mapping {
                eprintln!("[setdict] 内联属性字典 ← {:p}", mapping.as_ptr());
            }
        }
        core::mem::replace(&mut *self.attributes.borrow_mut(), mapping)
    }
}


/// **`new` 槽的 `__new__` 桥接**（第 607 轮探针版 ✓）：只给 `super_lookup` 用 ✓，不进类型字典 ✗。
pub(crate) fn new_slot_bridge_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(owner) = bound.filter(|this| instance.is_type_object(*this)) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "descriptor '__new__' of type object needs an argument",
        ));
    };
    let owner_type = owner.cast::<crate::TypeObject>();
    let (target, rest) = match args.first().copied() {
        Some(first) if instance.is_type_object(first) => {
            (first.cast::<crate::TypeObject>(), &args[1..])
        }
        _ => (owner_type, args),
    };
    // SAFETY: owner 是存活类对象，由注册表持有。
    let Some(slot) = (unsafe { owner_type.as_ref() }).slots().new else {
        return Err(instance.raise_builtin_error("TypeError", "cannot create instances"));
    };
    // SAFETY: 槽位契约见 `NewFn`。
    unsafe { slot(target, rest, instance) }
}

pub(crate) static NEW_BRIDGE_FUNCTION: std::sync::Mutex<Option<usize>> = std::sync::Mutex::new(None);

pub(crate) fn new_bridge_function(instance: &Instance) -> Option<NonNull<Header>> {
    if let Ok(guard) = NEW_BRIDGE_FUNCTION.lock() {
        if let Some(pointer) = *guard {
            return NonNull::new(pointer as *mut Header);
        }
    }
    let function_type = instance.hot_type(HotId::BuiltinFunctionOrMethod)?;
    let object = instance
        .alloc(BuiltinFunctionObject::new(
            function_type,
            "__new__",
            core::cell::Cell::new(new_slot_bridge_native),
        ))
        .into_raw()
        .cast::<Header>();
    if let Ok(mut guard) = NEW_BRIDGE_FUNCTION.lock() {
        *guard = Some(object.as_ptr() as usize);
    }
    Some(object)
}

/// `OM-40`：列出属性字典。
pub(crate) unsafe fn attribute_traverse(ptr: *mut Header, visit: &mut dyn FnMut(*mut Header)) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<AttributeObject>() };
    if let Some(mapping) = object.attributes() {
        visit(mapping.as_ptr());
    }
}

/// `OM-40`／`OM-20` ②：交出属性字典。
pub(crate) unsafe fn attribute_clear(ptr: *mut Header, instance: &Instance) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<AttributeObject>() };
    static TB_CLEAR_DEBUG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if crate::diag::flag_cached("PYAWA_TB_CLEAR_DEBUG", &TB_CLEAR_DEBUG) {
        // SAFETY: ptr 存活（调用方契约）。
        let ty = unsafe { &*ptr }.ty();
        if unsafe { ty.as_ref() }.name() == "traceback" {
            let payload = object.attributes();
            // SAFETY: 两个字典都由 ptr 持有，存活。
            let payload_keys: Vec<String> = payload
                .map(|dict| {
                    unsafe { &*dict.as_ptr().cast::<crate::builtin_objects::DictObject>() }
                        .entries()
                        .into_iter()
                        .map(|(key, _)| instance.text_of(key).unwrap_or("?").to_owned())
                        .collect()
                })
                .unwrap_or_default();
            let frame_pointer = payload.and_then(|dict| {
                // SAFETY: 字典由 ptr 持有，存活。
                let dictionary = unsafe { &*dict.as_ptr().cast::<crate::builtin_objects::DictObject>() };
                let key = instance.new_str("tb_frame");
                let found = dictionary
                    .find_live_position(|existing| instance.text_of(existing) == Some("tb_frame"));
                let _ = key;
                found.map(|position| {
                    dictionary.entry(position).map(|(_, value)| value.as_ptr() as usize)
                }).flatten()
            });
            eprintln!(
                "[tb-clear] ptr={ptr:p} payload_keys={payload_keys:?} frame={frame_pointer:?}",
            );
        }
    }
    if let Some(mapping) = object.set_attributes(None) {
        // SAFETY: 该引用由本对象持有。
        unsafe { instance.release_object(mapping.as_ptr()) };
    }
}

impl FunctionObject {
    /// 见 [`TupleObject::slots`]：默认值可能指向别的对象（甚至函数自己）。
    pub fn slots() -> Slots {
        Slots::new(Self::dealloc)
            .with_traverse(function_traverse)
            .with_clear(function_clear)
    }

    /// code object（**借用**的裸引用）。
    pub fn code(&self) -> NonNull<Header> {
        self.code
    }

    /// 位置参数默认值（**借用**）。
    pub fn defaults(&self) -> &[NonNull<Header>] {
        &self.defaults
    }

    /// 设置位置参数默认值（**新引用**，由本对象接手）。
    pub fn set_defaults(&mut self, defaults: Vec<NonNull<Header>>) {
        self.defaults = defaults;
    }

    /// 闭包（**借用**的 cell 列表；建帧时装进自由槽）。
    pub fn closure(&self) -> Vec<NonNull<Header>> {
        self.closure.borrow().clone()
    }

    /// **W6-3**：借用闭包表（不 clone），供建帧时直接读。
    pub(crate) fn closure_slice(&self) -> core::cell::Ref<'_, [NonNull<Header>]> {
        core::cell::Ref::map(self.closure.borrow(), |items| items.as_slice())
    }

    /// 设置闭包（**新引用**，由本对象接手；返回旧的，调用方负责释放）。
    pub fn set_closure(&self, items: Vec<NonNull<Header>>) -> Vec<NonNull<Header>> {
        core::mem::replace(&mut *self.closure.borrow_mut(), items)
    }

    /// 仅关键字参数默认值（**借用**的 `dict`）。
    pub fn kwdefaults(&self) -> Option<NonNull<Header>> {
        self.kwdefaults
    }

    /// 设置仅关键字默认值（**新引用**，由本对象接手；返回被顶下来的旧值）。
    pub fn set_kwdefaults(&mut self, kwdefaults: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        core::mem::replace(&mut self.kwdefaults, kwdefaults)
    }

    /// **`__globals__`**（**借用**；`MAKE_FUNCTION` 之后就有）。
    pub fn globals(&self) -> Option<NonNull<Header>> {
        *self.globals.borrow()
    }

    /// 设置 `__globals__`（**新引用**，由本对象接手；返回被顶下来的旧值）。
    /// `__annotate__`（**借用**；没有就是 `None`）。
    pub fn annotate(&self) -> Option<NonNull<Header>> {
        *self.annotate.borrow()
    }

    /// 换 `__annotate__`，返回旧值（**调用方负责归还**）。
    pub fn set_annotate(&self, value: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        self.annotate.replace(value)
    }

    /// `__annotations__` 的缓存（**借用**；没算过就是 `None`）。
    pub fn annotations_cache(&self) -> Option<NonNull<Header>> {
        *self.annotations_cache.borrow()
    }

    /// 换 `__annotations__` 缓存，返回旧值（**调用方负责归还**）。
    pub fn set_annotations_cache(
        &self,
        value: Option<NonNull<Header>>,
    ) -> Option<NonNull<Header>> {
        self.annotations_cache.replace(value)
    }

    pub fn set_globals(&self, value: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        self.globals.replace(value)
    }

    /// **`__name__` 的覆盖值**（**借用**；`None` ⇒ 用 code object 的名字 ✓）。
    ///
    /// 四个覆盖值都由 `function.__dict__` 里的 `function_attribute_descriptor` 的
    /// `__set__`／`__delete__` 写（**数据描述符**语义 ✓，与参照的 getset／member descriptor 同形 ✓）。
    pub fn name_override(&self) -> Option<NonNull<Header>> {
        *self.name_override.borrow()
    }

    /// 换 `__name__` 覆盖值，返回旧值（**调用方负责归还**）。
    pub fn set_name_override(&self, value: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        self.name_override.replace(value)
    }

    /// **`__qualname__` 的覆盖值**（**借用**；`None` ⇒ code object 的 qualname ✓）。
    pub fn qualname_override(&self) -> Option<NonNull<Header>> {
        *self.qualname_override.borrow()
    }

    /// 换 `__qualname__` 覆盖值，返回旧值（**调用方负责归还**）。
    pub fn set_qualname_override(
        &self,
        value: Option<NonNull<Header>>,
    ) -> Option<NonNull<Header>> {
        self.qualname_override.replace(value)
    }

    /// **`__doc__` 的覆盖值**（**借用**；`None` ⇒ code object 的文档串 ✓）。
    pub fn doc_override(&self) -> Option<NonNull<Header>> {
        *self.doc_override.borrow()
    }

    /// 换 `__doc__` 覆盖值，返回旧值（**调用方负责归还**）。
    pub fn set_doc_override(&self, value: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        self.doc_override.replace(value)
    }

    /// **`__module__` 的覆盖值**（**借用**；`None` ⇒ 从 `__globals__` 取 ✓）。
    pub fn module_override(&self) -> Option<NonNull<Header>> {
        *self.module_override.borrow()
    }

    /// 换 `__module__` 覆盖值，返回旧值（**调用方负责归还**）。
    pub fn set_module_override(&self, value: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        self.module_override.replace(value)
    }

    /// **`__name__` 默认值缓存**（**借用**；`None` ⇒ 还没生成过 ✓）。
    pub fn name_cache(&self) -> Option<NonNull<Header>> {
        *self.name_cache.borrow()
    }

    /// **`__qualname__` 默认值缓存**（同上）。
    pub fn qualname_cache(&self) -> Option<NonNull<Header>> {
        *self.qualname_cache.borrow()
    }

    /// **`__module__` 默认值缓存**（同上）。
    pub fn module_cache(&self) -> Option<NonNull<Header>> {
        *self.module_cache.borrow()
    }
}

py_object! {
    /// **内部哨兵**：`CALL` 的"没有 self"槽位（参照实现在栈上放 `NULL` 指针）。
    ///
    /// *内部*：它**不**进 `TS-41` 的内建类型表，也**禁止**暴露给 Python 代码——
    /// Python 侧看到的永远是 `None`。
    pub struct NullObject {}
}
