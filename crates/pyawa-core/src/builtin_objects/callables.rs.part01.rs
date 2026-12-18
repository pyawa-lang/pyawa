use crate::HotId;
use super::prelude::*;


/// 原生（Rust 实现）可调用的签名（`AB-24` 的宿主函数最终也走这条）。
///
/// 实参是**借用视图**——要留住的必须自己 incref；返回值是**新引用**。
/// 出错时返回 [`crate::ExecError`]（脚本异常经它冒泡）。
pub type NativeFn = unsafe fn(
    &Instance,
    Option<NonNull<Header>>,
    &[NonNull<Header>],
    &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError>;

py_object! {
    /// **原生可调用对象**（`builtin_function_or_method`）：Rust 函数 ＋ 一个名字。
    ///
    /// 它是 `AB-24`／`AB-25` 的宿主函数、`__build_class__` 一类内建函数的落点；
    /// 绑定了 `self` 的形态（`[].append`）只是多带一个 `self`（本层用 `MethodObject` 表达绑定，
    /// 故这里只存函数与名字）。
    pub struct BuiltinFunctionObject {
        /// 名字（`repr` 用；最终应当是 `str` 对象）。
        name: &'static str,
        /// Rust 实现。
        function: Cell<NativeFn>,
    }
}

py_object! {
    /// **绑定方法**：函数 ＋ 要绑上去的 `self`（两者都持有一份引用）。
    ///
    /// `OM-11` 的 `getattr` 在类型字典里查到函数时产出它：`obj.method`（**不调用**）拿到的是
    /// 这个对象，而 `obj.method()`（编译器的取方法位）仍然走"函数 ＋ `self`"的栈形态。
    /// 有了它，`OM-14` 的子类分派（`__init__`／`__new__`／`__del__` 的覆写）与生成器方法
    /// （`send`／`throw`／`close`）才有落点。
    pub struct MethodObject {
        /// 函数对象（**本对象持有一份引用**）。
        function: NonNull<Header>,
        /// 绑定的实例（**本对象持有一份引用**）。
        this: NonNull<Header>,
    }
}

py_object! {
    /// **用户定义的类**的实例载荷：带一个属性字典（`STORE_ATTR` 写这里）。
    ///
    /// `TS-43`：载荷布局由实现自选。**为什么单独一个类型**：参照实现里 `object()` **没有**
    /// `__dict__`，而用户类的实例有——把字典挂在 `PlainObject` 上就会把 `object()` 也带偏。
    pub struct AttributeObject {
        /// 属性字典（惰性创建）。
        attributes: RefCell<Option<NonNull<Header>>>,
    }
}

py_object! {
    /// `function` 的实例：一个 code object ＋ 默认值。
    ///
    /// **注解与 `__qualname__` 都已就位**（`SET_FUNCTION_ATTRIBUTE` 的 16／2 与 `code_with_qualname`）；
    /// 仍缺的是**闭包**（`COPY_FREE_VARS` 一族）；下面这行是历史沿革
    /// 的其余标志位（实测 8 ＝ closure、16 ＝ annotate）与属性族补齐。
    pub struct FunctionObject {
        /// 被执行的 code object（**本对象持有一份引用**）。
        code: NonNull<Header>,
        /// 位置参数默认值（对齐到**尾部**若干位置参数，与参照实现一致）。
        defaults: Vec<NonNull<Header>>,
        /// 仅关键字参数默认值（`dict`，可为空）。
        kwdefaults: Option<NonNull<Header>>,
        /// **`__globals__`**：函数**定义处**的全局映射（**本对象持有一份引用**）。
        ///
        /// `MAKE_FUNCTION` 时从当前帧取（`BC-57` 的 `LOAD_GLOBAL` 要它）；
        /// 模块体的帧没有单独的全局表，此时取它的**命名空间**。
        globals: RefCell<Option<NonNull<Header>>>,
        /// **闭包**（`SET_FUNCTION_ATTRIBUTE` 的 bit3 `closure(8)`；第 82 轮接线）：
        /// 值是 **cell 元组**，建帧时装进自由槽（`CPython` 3.11+ 在建帧阶段做）。
        closure: RefCell<Vec<NonNull<Header>>>,
        /// **`__annotate__`**（`SET_FUNCTION_ATTRIBUTE` 的 bit4；3.14 的**延迟注解**协议，
        /// `SPEC-bytecode.md` §… 的表与 `SPEC-type-system.md` 都要求它存在）。
        ///
        /// 值是那个"按 `format` 参数产出注解字典"的**可调用对象**（本对象持一份引用）；
        /// `__annotations__` 已落地（惰性调用 ＋ 缓存）；`__annotate_func__`／
        /// `__annotations_cache__` 在参照实现里**不是**函数属性（那是 `typing` 自己对象上的名字）。
        annotate: RefCell<Option<NonNull<Header>>>,
        /// **`__annotations__` 的缓存**（实测：同一函数的 `f.__annotations__` 是**同一对象**，
        /// 且 `__annotate__` 只被调用**一次**）。
        annotations_cache: RefCell<Option<NonNull<Header>>>,
        // **可写属性的覆盖值组**（`py_object!` 第二臂：`new` 不收它们 ✓）：
        // 参照 3.14 实测：`f.__name__ = …`／`f.__qualname__ = …`／`f.__doc__ = …`／
        // `f.__module__ = …` **不**写进实例字典 ✓（`f.__dict__` 仍是 `{}` ✓），也不碰
        // code object —— 是函数对象自己的槽 ✓。`None` ＝ 用 code object／`__globals__`
        // 的默认值；`Some(None 单例)` ＝ 显式覆盖成 `None`（`del f.__doc__` 之后就是它 ✓）。
        {
            /// `__name__` 的覆盖值。
            name_override: RefCell<Option<NonNull<Header>>>,
            /// `__qualname__` 的覆盖值。
            qualname_override: RefCell<Option<NonNull<Header>>>,
            /// `__doc__` 的覆盖值（`del` 之后是 `Some(None 单例)` ✓）。
            doc_override: RefCell<Option<NonNull<Header>>>,
            /// `__module__` 的覆盖值（`del` 之后是 `Some(None 单例)` ✓）。
            module_override: RefCell<Option<NonNull<Header>>>,
            // **默认值缓存**（task-22）：参照实测 —— `f.__name__`／`f.__qualname__`／`f.__module__`
            // 每次给的是**同一个对象** ✓（官方 `test_decorators` 里
            // `assertIs(getattr(wrapper, attr), getattr(func, attr))` 就靠这个身份成立 ✓）。
            // 本层这些默认值来自 code object 的 Rust 字符串／`__globals__` 的文本 ⇒ 先前每次都
            // `new_str` ✗ ⇒ 每次都是新对象 ✗ ⇒ `assertIs` 必红 ✗。这里首次取值时生成并各持一份，
            // 之后给同一个对象 ✓（`__name__`／`__qualname__` 不可删 ✓；`__module__` 的 `del`
            // 走覆盖字段 `Some(None)` ✓，缓存被覆盖值遮住 ✓）。
            /// `__name__` 默认值的缓存（`None` ＝ 还没生成过）。
            name_cache: RefCell<Option<NonNull<Header>>>,
            /// `__qualname__` 默认值的缓存。
            qualname_cache: RefCell<Option<NonNull<Header>>>,
            /// `__module__` 默认值的缓存。
            module_cache: RefCell<Option<NonNull<Header>>>,
        }
    }
}

/// `slice(...)`：`slice(stop)`／`slice(start, stop[, step])`（实测的三种形态）。
pub unsafe fn classmethod_new(
    class: NonNull<crate::TypeObject>,
    args: &[NonNull<Header>],
    instance: &Instance,
) -> Result<NonNull<Header>, crate::ExecError> {
    // **无参也合法** ✓（第 186 轮实测：参照的 `classmethod()` 默认 `f=None` ✓ ——
    // `Lib/importlib/_bootstrap.py` 正是这么用的 ✓）。
    let function = match args.first() {
        Some(given) => *given,
        None => instance.singletons().none(),
    };
    instance.retain(function);
    // **用调用方给的那个类** ✓（同 `staticmethod_new` ✓；`Lib/abc.py` 的
    // `class abstractclassmethod(classmethod)` 就靠这条 ✓）。
    let ty = class;
    // **走宏生成的 `new`** ✓（它接收字段作参数 ✓）：这样既符合规范 ✓，也消掉「never used」警告 ✓
    //（第 158 轮的教训 ✓：直接写字面量会绕过它 ✗）。
    Ok(instance
        .alloc_payload(ClassMethodObject::new(ty, function))
        .cast::<Header>())
}

/// **造一个 `classmethod` 包装对象**（**新引用**；round 122 给 `dict.fromkeys` 类级绑定用 ✓）。
pub fn new_classmethod(instance: &Instance, function: NonNull<Header>) -> NonNull<Header> {
    let ty = instance.hot_type(HotId::ClassMethod)
        .expect("classmethod 在引导期已登记");
    instance.retain(function);
    instance
        .alloc_payload(ClassMethodObject::new(ty, function))
        .cast::<Header>()
}

/// **`staticmethod.__get__`／`classmethod.__get__` 的实参口径**（`P3-17`）
///
/// 参照 3.14.4 实测：
/// - 实参个数 1 或 2 ✓（0 ⇒ `TypeError: __get__ expected at least 1 argument, got 0`；
///   3+ ⇒ `TypeError: __get__ expected at most 2 arguments, got N` ✓）；
/// - `obj is None` **且** `owner` 缺省或 `None` ⇒ `TypeError: __get__(None, None) is invalid` ✓；
/// - `owner` 显式 `None` 与"缺省"同义 ✓。

/// **内建"包装对象"的载荷布局核对**（防止把 Python 子类实例当内建载荷读 ⇒ UB／崩溃 ✗）。
///
/// 本层 `class X(classmethod)` 这类**内建类型的 Python 子类**目前落在**通用 `AttributeObject`
/// 布局**上（`classes.rs` 的 `AB-58` 布局表只纳了容器／数值族 ✗）⇒ 载荷里**没有**被包的
/// 函数 ✗。描述符 `__get__` 若照 `ClassMethodObject` 强转就会读到 NULL（实测 abort ✗）。
/// 判据：**类型同名**（正常路径 ✓），或**实例尺寸与该内建类型一致**（将来的"布局沿用"档 ✓）。
/// 两者都不满足 ⇒ 回一句可定位的 `TypeError`（**不崩** ✓，也不伪装成差异 ✓）。
pub(crate) fn builtin_wrapper_layout_ok(
    instance: &Instance,
    wrapper: NonNull<Header>,
    base_name: &str,
    expected_size: usize,
) -> bool {
    let wrapper_type = instance.type_of(wrapper);
    if instance.type_name(wrapper_type) == base_name {
        return true;
    }
    // SAFETY: wrapper_type 由注册表持有。
    unsafe { wrapper_type.as_ref() }.instance_size() == expected_size
}

/// "内建包装对象的 Python 子类还没有布局支持" 的统一错误（**如实报未接线** ✓）。
pub(crate) fn wrapper_layout_unsupported(
    instance: &Instance,
    wrapper: NonNull<Header>,
    base_name: &str,
) -> crate::ExecError {
    let actual = instance.type_name(instance.type_of(wrapper));
    instance.raise_builtin_error(
        "TypeError",
        &format!(
            "'{actual}' 是 '{base_name}' 的 Python 子类，本层还没有它的布局支持 \
             （{base_name} 的载荷不可用）"
        ),
    )
}

pub(crate) fn descriptor_get_target(
    instance: &Instance,
    args: &[NonNull<Header>],
) -> Result<(Option<NonNull<Header>>, Option<NonNull<Header>>), crate::ExecError> {
    if args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "__get__ expected at least 1 argument, got 0",
        ));
    }
    if args.len() > 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("__get__ expected at most 2 arguments, got {}", args.len()),
        ));
    }
    let none = instance.singletons().none();
    let obj = args.first().copied().filter(|value| *value != none);
    let owner = args.get(1).copied().filter(|value| *value != none);
    if obj.is_none() && owner.is_none() {
        return Err(instance.raise_builtin_error("TypeError", "__get__(None, None) is invalid"));
    }
    Ok((obj, owner))
}

/// **`staticmethod.__get__(obj, owner=None)`** ✓（`P3-17`）：交回**被包的函数本身** ✓
/// （类访问与实例访问一样 ✓；参照实测 `S.__dict__['s'].__get__(None, S)` 就是那个函数 ✓）。
pub unsafe fn staticmethod_descriptor_get(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let Some(wrapper) = bound else {
        // 类级取用（`staticmethod.__get__(wrapper, obj, owner)`）本层没接线 ⇒ 如实报缺 self。
        return Err(instance.raise_builtin_error(
            "TypeError",
            "descriptor '__get__' for 'staticmethod' objects needs an argument",
        ));
    };
    // 实参校验照参照（含 `__get__(None, None) is invalid` ✓）。
    let _ = descriptor_get_target(instance, args)?;
    // **布局核对**（Python 子类实例可能是通用布局 ⇒ 不能当 `StaticMethodObject` 读 ✓）。
    if !builtin_wrapper_layout_ok(
        instance,
        wrapper,
        "staticmethod",
        core::mem::size_of::<StaticMethodObject>(),
    ) {
        return Err(wrapper_layout_unsupported(instance, wrapper, "staticmethod"));
    }
    // SAFETY: 布局核对过（类型同名或实例尺寸一致）⇒ 可以按 `StaticMethodObject` 读载荷。
    let inner = unsafe { &*wrapper.as_ptr().cast::<StaticMethodObject>() }.function();
    Ok(instance.retain(inner))
}

/// **`classmethod.__get__(obj, owner=None)`** ✓（`P3-17`）：交回**绑到类上的方法** ✓。
///
/// 参照实测：`obj is None` ⇒ 绑到 `owner` ✓；`obj` 是实例 ⇒ 绑到 `owner`（缺省则 `type(obj)` ✓）；
/// `owner` 不要求是类型（`classmethod.__get__(inst, 42)` 就给 `42` 绑上 ✓）。
/// 这条是 `Lib/abc.py` 的 `class abstractclassmethod(classmethod)` 之所以能工作的基础 ✓。
pub unsafe fn classmethod_descriptor_get(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let Some(wrapper) = bound else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "descriptor '__get__' for 'classmethod' objects needs an argument",
        ));
    };
    let (obj, owner) = descriptor_get_target(instance, args)?;
    // **布局核对**（同 `staticmethod.__get__` ✓）：子类实例不该被当 `ClassMethodObject` 读 ✓。
    if !builtin_wrapper_layout_ok(
        instance,
        wrapper,
        "classmethod",
        core::mem::size_of::<ClassMethodObject>(),
    ) {
        return Err(wrapper_layout_unsupported(instance, wrapper, "classmethod"));
    }
    // `owner` 缺省时：`obj is None` 那条已被 `descriptor_get_target` 挡掉 ⇒ 这里 obj 一定在 ✓。
    let this = match owner {
        Some(owner) => owner,
        None => instance
            .type_of(obj.expect("上面保证 obj 存在"))
            .cast::<Header>(),
    };
    // SAFETY: 绑定契约保证 `wrapper` 是存活的 classmethod 对象。
    let inner = unsafe { &*wrapper.as_ptr().cast::<ClassMethodObject>() }.function();
    // 绑定方法对象要各持一份引用（`OM-16`）。
    instance.retain(inner);
    instance.retain(this);
    Ok(instance
        .alloc(MethodObject::new(
            instance.hot_type(HotId::Method).expect("method 已登记"),
            inner,
            this,
        ))
        .into_raw()
        .cast::<Header>())
}

impl BuiltinFunctionObject {
    /// 见 [`TupleObject::slots`]：本身不持有对象引用（名字是静态串）。
    pub fn slots() -> Slots {
        Slots::new(Self::dealloc).with_repr(builtin_function_repr)
    }

    /// 名字。
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Rust 实现。
    pub fn function(&self) -> NativeFn {
        self.function.get()
    }
}

/// **原生可调用对象的名字类属性**（第 406 轮 ✓）：`fractions.py` 在**导入期**读
/// `fallback_operator.__name__`（`fallback_operator` 是 `operator.add` 这种**内建函数** ✓）
/// 来拼 `forward.__name__ = '__' + … + '__'` ✓ —— 先前 `builtin_function_or_method` 类型
/// **没有 getattr 槽** ✗ ⇒ 一律 `AttributeError` ✓。
///
/// 面：`__name__`／`__qualname__`（都回名字 ✓）、`__doc__`（**如实给空串** ✗：本层原生
/// 函数没有逐函数文档串；参照给的是各函数的 C 文档 ✓）。
pub unsafe fn builtin_function_getattr(
    ptr: *mut Header,
    name: &str,
    instance: &Instance,
) -> Option<NonNull<Header>> {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<BuiltinFunctionObject>() };
    // **`__module__`**（round 69 起有；task-6 起**如实报告来源模块** ✓）：参照的
    // `builtin_function_or_method` 报告**来源 C 模块**（实测 3.14.4：`len.__module__ == 'builtins'`、
    // `_csv.reader.__module__ == '_csv'`、`math.sqrt.__module__ == 'math'`、`sys.exit.__module__ == 'sys'`）。
    //
    // 本层对象只存名字与函数指针 ⇒ 来源模块由**模块安装的集中路径**登记进每实例旁表
    // （[`Instance::register_namespace_native_modules`]）；没登记 ⇒ 沿用既有 `builtins` 口径 ✓
    // （内建命名空间里创建的函数、core 自造的原生函数都是这一档）。
    // `builtins` 这个默认值让 `inspect.getmodule`／`doctest.DocTestSuite` 不再在 `_from_module` 里抛
    // `ValueError: object must be a class or function` ✗（`test_collections`／`test_itertools`／
    // `test_metaclass` 的 `load_tests` 都卡在这里 ✓；跳过这些内建函数的递归即可 ✓）。
    if name == "__module__" {
        // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
        let pointer = unsafe { NonNull::new_unchecked(ptr) };
        let module = instance
            .builtin_function_module(pointer)
            .unwrap_or_else(|| "builtins".to_owned());
        return Some(instance.new_str(&module));
    }
    // **`__text_signature__`**（round 86）：`inspect.signature` 解析内建可调用对象的入口 ✓。
    if name == "__text_signature__" {
        return Some(match instance.text_signature(unsafe { NonNull::new_unchecked(ptr) }) {
            Some(signature) => instance.new_str(&signature),
            None => instance.new_none(),
        });
    }
    // **`__reduce__` 返回名字串**（round 111）：参照的 `iter.__reduce__()` ⇒ `'iter'` ✓ ——
    // `pickle` 的 `save_reduce` 见到字符串就按 `save_global(obj, rv)` 存 ✓
    //（否则落到 `object.__reduce_ex__` ⇒ 找 `builtins.builtin_function_or_method` ✗ ——
    // 迭代器 `__reduce__` 元的第一个元素正是内建 `iter`／`reversed` ✓，`test_iterator_pickle` 卡在这 ✓）。
    if name == "__reduce__" {
        let handler: crate::NativeFn = builtin_function_reduce_native;
        let builtin_type = instance.hot_type(HotId::BuiltinFunctionOrMethod)
            .expect("引导期已登记");
        let native = instance.alloc(BuiltinFunctionObject::new(
            builtin_type,
            "__reduce__",
            core::cell::Cell::new(handler),
        ));
        let native_raw = native.into_raw().cast::<Header>();
        // SAFETY: 方法对象要自己那份 self（`OM-16`）；ptr 是本类型的存活对象。
        unsafe { instance.incref_object(ptr) };
        let bound = instance.alloc(MethodObject::new(
            instance.hot_type(HotId::Method).expect("method 已登记"),
            native_raw,
            unsafe { NonNull::new_unchecked(ptr) },
        ));
        return Some(bound.into_raw().cast::<Header>());
    }
    let text = match name {
        "__name__" | "__qualname__" => object.name(),
        "__doc__" => "",
        _ => return None,
    };
    Some(instance.new_str(text))
}

/// `builtin.__reduce__()`：返回**名字串** ✓（`pickle.save_reduce` 按 `save_global` 存 ✓）。
#[allow(unsafe_code)]
fn builtin_function_reduce_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let Some(function) = bound else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "__reduce__() 需要内建函数实例",
        ));
    };
    // SAFETY: 绑定的是本类型的存活对象。
    let object = unsafe { &*function.as_ptr().cast::<BuiltinFunctionObject>() };
    Ok(instance.new_str(object.name()))
}

/// 原生可调用对象的 `repr`：`<built-in function len>`（实测）。
pub unsafe fn builtin_function_repr(ptr: *mut Header, _instance: &Instance) -> Result<String, ExecError> {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<BuiltinFunctionObject>() };
    Ok(format!("<built-in function {}>", object.name()))
}

/// **`AB-58`**：定长宿主布局的 `dealloc` 槽——载荷**存储**由 VM 释放。
///
/// 宿主在载荷里自己持有的东西由宿主的 `dealloc`（`OM-14`）放掉，那是**另一个**槽位，
/// 见 `crates/pyawa-abi` 的宿主对象槽实现；这里只负责把 VM 分的那块内存还回去。
///
/// # Safety
///
/// 由 `Instance` 在计数归零、`clear` 跑过之后调用（`OM-20` ③）。
pub unsafe fn free_fixed_layout(ptr: *mut Header) {
    // SAFETY: 调用方保证 ptr 是本实例的定长宿主对象。
    let ty = unsafe { &*ptr }.ty();
    // SAFETY: ty 由注册表持有。
    let size = unsafe { &*ty.as_ptr() }.instance_size;
    let layout = core::alloc::Layout::from_size_align(size, core::mem::align_of::<Header>())
        .expect("宿主载荷尺寸溢出");
    // SAFETY: 这块内存正是 `alloc_host_object` 按同一 layout 分配的，且计数已归零。
    unsafe { std::alloc::dealloc(ptr.cast::<u8>(), layout) };
}

/// **Python 级终结器**（`OM-20` ①／`OM-14`）：按 `TS-44` 走属性通道找 `__del__` 并调用。
///
/// 布局无关：用户类实例（`AttributeObject`）与**宿主类型**及其 Python 子类都用它
/// （`AB-37`／`OM-14`：`tp_dealloc` 得能被 Python 覆写）。
///
/// 覆写里抛出的异常在参照实现里是"**被吞掉并报告**"（`OM-33` 的弱引用那条同理）；
/// 本层暂**吞掉**（报告机制要 `sys.unraisablehook`，随后补——清单里记着）。
pub unsafe fn python_level_finalize(ptr: *mut Header, instance: &Instance) {
    let object = NonNull::new(ptr).expect("调用方保证非空");
    // **Python 级 `__del__` 至多一次**（round 82，照参照 `tp_finalize`）：`header` 的保留位
    // （bit 4–7）禁止占用 ⇒ 用旁表 ✓。复活后再死**不再**跑 `__del__`（`ownership_shapes`
    // 的 `finalized 1` 行与参照逐字节一致 ✓；宿主终结器槽不受影响，`object_model` 的
    // "复活后再死可再终结"语义仍成立 ✓）。
    let pointer = ptr as usize;
    if instance.python_finalized_contains(pointer) {
        return;
    }
    instance.mark_python_finalized(pointer);
    // **特殊查找**（`_PyObject_LookupSpecial` ✓，第 578 轮）：参照取 `__del__` **只扫 `type(self)` 的 MRO** ✓
    //（不碰实例字典 ✗、不走 `__getattribute__`/'__getattr__' ✗）。MRO 里没有 ⇒ 参照**根本不调** ✗ ⇒
    // 这里直接返回 ✓ —— 同时掐掉 `super` 对象那条绕行 ✓：旧写法走完整 `getattr` ✗ ⇒ 对 `super` 会绕进
    // `super_lookup` ✓ 读它自己正在释放的属性字典 ✓（第 578 轮实测：**每个** `super()` 临时对象都走这条 ✓，
    // 崩溃的读者正是它 ✓）。
    if instance
        .type_lookup(instance.type_of(object), "__del__")
        .is_none()
    {
        return;
    }
    match crate::executor::call::call_object_method(instance, object, "__del__", &[]) {
        Ok(Some(result)) => {
            // SAFETY: result 是新引用。
            unsafe { instance.release_object(result.as_ptr()) };
        }
        Ok(None) => {}
        Err(crate::ExecError::Raised { exception }) => {
            // 吞掉并记在实例上（`pending_exception`），供宿主随后查看。
            // **RAII**：把 `Err` 那份所有权**移交 pending 槽**；被顶下来的旧 pending 由返回的
            // `PendingRef` 在 Drop 时归还（task-18 终结器真泄漏的结构性修法）。
            let _previous = exception.into_pending();
        }
        Err(_) => {}
    }
}

py_object! {
    /// **`classmethod`**（第 158 轮）：包一个可调用对象 ✓（**本对象持有一份引用**）。
    ///
    /// **已接线**：类型对象本身 ＋ `classmethod(f)` 构造 ✓ —— 这样 `Lib/abc.py:28` 的
    /// `class abstractclassmethod(classmethod):` 就能过 ✓（它需要一个**类型**做基类 ✓）。
    /// **未接线** ✗：描述符协议（`__get__` 绑定 `cls` ✓）⇒ 包好的方法还**不能真正绑定** ✓（如实登记 ✓）。
    pub struct ClassMethodObject {
        /// 被包起来的可调用对象（**本对象持有一份引用**）。
        function: NonNull<Header>,
    }
}

/// **`classmethod`／`staticmethod` 的"委派属性"名单**（task-22）。
///
/// 参照 3.14.4 实测：这两个包装体**不自己实现**这五项 ⇒ 直接从被包对象上取 ✓
/// （与 `functools.WRAPPER_ASSIGNMENTS` 同一族 ✓）。动因：官方 `test_decorators` 的
/// `check_wrapper_attrs` 逐项 `assertIs(getattr(wrapper, attr), getattr(func, attr))` ✓ ——
/// 先前一律 `AttributeError: 'classmethod' object has no attribute '__module__'` ✗
///（`TestDecorators.test_classmethod` 的首 fail ✓）。
const WRAPPER_DELEGATED_ATTRIBUTES: [&str; 5] =
    ["__module__", "__qualname__", "__name__", "__doc__", "__annotations__"];

/// 把 `name` 委派给**被包对象**：命名单里的项 ⇒ `inner` 上取（**新引用** ✓）；否则 `None` ✓。
fn wrapper_delegate(
    instance: &Instance,
    inner: NonNull<Header>,
    name: &str,
) -> Option<NonNull<Header>> {
    if !WRAPPER_DELEGATED_ATTRIBUTES.iter().any(|candidate| *candidate == name) {
        return None;
    }
    // `attribute_optional_of` 交的是**新引用**（与 `Attribute::Owned` 同款 ✓）；
    // 取不到（被包对象没有这个名字）⇒ `None` ⇒ 外层照旧报 `AttributeError` ✓
    //（参照此时报的是**被包对象**那句 `'int' object has no attribute …` —— 如实记偏差 ✓）。
    instance.attribute_optional_discarding(inner, name)
}

/// **`classmethod`／`staticmethod` 的属性面**（第 346 轮：`__func__` 与 `__wrapped__` ✓；
/// task-22：加五项**委派属性** ✓，见 [`WRAPPER_DELEGATED_ATTRIBUTES`]）。
///
/// 实测原形 ✓：上限榜上 `AttributeError: 'classmethod' object has no attribute '__func__'` × **39** 个模块
/// （`Lib/` 里到处是 `cls.__func__`／`f.__func__` 的用法 ✓ —— 例如 `abc.py`／`functools.py` 一带 ✓）。
pub unsafe fn classmethod_getattr(
    ptr: *mut Header,
    name: &str,
    instance: &Instance,
) -> Option<NonNull<Header>> {
    // SAFETY: ptr 由槽位契约保证是本类型的存活对象。
    let object = unsafe { &*ptr.cast::<ClassMethodObject>() };
    match name {
        "__func__" | "__wrapped__" => Some(instance.retain(object.function())),
        // **`__isabstractmethod__` 委托底层函数**（round 235）：参照 3.10+ 的
        // `classmethod.__isabstractmethod__` 就是 `__func__.__isabstractmethod__`（没有给 `False` ✓）——
        // `Lib/abc.py` 的 `abstractclassmethod` 一族靠它判抽象 ✓；先前没有这个属性 ✗
        //（`test_abc.test_abstractclassmethod_basics` 的 `foo.__isabstractmethod__` ✓）。
        "__isabstractmethod__" => Some(
            instance
                .attribute_optional_of(object.function(), "__isabstractmethod__")
                .ok()
                .flatten()
                .unwrap_or_else(|| instance.retain(instance.singletons().boolean(false))),
        ),
        _ => wrapper_delegate(instance, object.function(), name),
    }
}


/// **`classmethod` 的 `repr`**（task-22）：参照 `<classmethod(<function func at 0x…>)>` ✓
/// —— 内层用 [`Instance::object_repr`]（**同一处 repr 口径** ✓，不另写一套 ✓）。
///
/// 动因：官方 `test_decorators.check_wrapper_attrs` 用 `repr` 的**精确形状**做断言 ✓
///（`'<classmethod({!r})>'` ✓）；先前落到默认 `<classmethod object at 0x…>` ✗。
pub(crate) unsafe fn classmethod_repr(
    ptr: *mut Header,
    instance: &Instance,
) -> Result<String, crate::ExecError> {
    // SAFETY: ptr 由槽位契约保证是本类型的存活对象。
    let object = unsafe { &*ptr.cast::<ClassMethodObject>() };
    let inner = instance.object_repr(object.function())?;
    Ok(format!("<classmethod({inner})>"))
}

/// **`staticmethod` 的 `repr`**（task-22）：参照 `<staticmethod(<function func at 0x…>)>` ✓。
pub(crate) unsafe fn staticmethod_repr(
    ptr: *mut Header,
    instance: &Instance,
) -> Result<String, crate::ExecError> {
    // SAFETY: ptr 由槽位契约保证是本类型的存活对象（与 `classmethod` 同载荷 ✓）。
    let object = unsafe { &*ptr.cast::<ClassMethodObject>() };
    let inner = instance.object_repr(object.function())?;
    Ok(format!("<staticmethod({inner})>"))
}

/// **`staticmethod` 实例**直接可调用**（task-22 附带；参照 3.10+ 的语义：`staticmethod(f)(*a) == f(*a)` ✓）。
///
/// 动因：官方 `test_decorators.TestDecorators.test_staticmethod` 就 `wrapper(1)` ✓；
/// 先前报 `'staticmethod' object is not callable` ✗。**`classmethod` 仍然不可调用** ✓
///（参照同 ✓ —— 那条别动 ✓）。
unsafe fn staticmethod_call(
    ptr: *mut Header,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
    instance: &Instance,
) -> Result<NonNull<Header>, crate::ExecError> {
    // SAFETY: ptr 由槽位契约保证是本类型的存活对象。
    let object = unsafe { &*ptr.cast::<StaticMethodObject>() };
    // `call_value` 吃**借用视图**、给**新引用** ✓（与本槽的契约同款 ✓）⇒ 直接转交 ✓。
    crate::executor::call::call_value(instance, object.function(), args, kwargs)
}

/// **绑定 `method` 的属性面**（第 259 轮 ✓）：`__self__` ⇒ 绑定的实例 ✓、
/// `__func__`／`__wrapped__` ⇒ 函数 ✓ —— 模板是第 346 轮给 `classmethod`／`staticmethod` 补的那一对 ✓
/// （那一轮是 39 个模块的卡点 ✓；绑定方法的这两格此前**完全没有** ✗ ⇒ 实测
/// `m.__self__` 报 `AttributeError: 'method' object has no attribute '__self__'` ✗）。
pub unsafe fn method_getattr(
    ptr: *mut Header,
    name: &str,
    instance: &Instance,
) -> Option<NonNull<Header>> {
    // SAFETY: ptr 由槽位契约保证是本类型的存活对象。
    let object = unsafe { &*ptr.cast::<MethodObject>() };
    match name {
        "__self__" => Some(instance.retain(object.this())),
        "__func__" => Some(instance.retain(object.function())),
        // **`__wrapped__` 委托给被绑函数自己的属性**（round 114 真语义）：参照的绑定方法把
        // 未知属性**转发给底层函数** ✓ —— `dataclasses` 生成的 `__repr__` 带 `__wrapped__`
        //（`__create_fn__.<locals>.__repr__`）⇒ `dc.__repr__.__wrapped__` 必须给那个原函数 ✓；
        // 先前直接给 **函数本身** ✗ ⇒ `pprint._format` 的 dataclass 包装判据
        //（`"__create_fn__" in object.__repr__.__wrapped__.__qualname__`）为假 ⇒
        // **dataclass 不换行** ✗（`test_pprint.test_larger_dataclass`／`test_recursive_dataclass` ✓）。
        "__wrapped__" => match instance.attribute_optional_of(object.function(), "__wrapped__") {
            Ok(Some(value)) => Some(value),
            _ => None,
        },
        // **函数面代理**（第 276 轮 ✓）：参照里绑定方法把 `__qualname__`／`__name__` 等转发给被绑函数 ✓
        //（实测 `d.__setitem__.__qualname__ == 'D.__setitem__'` ✓）。先前没有这几格 ✗ ⇒ AttributeError ✗。
        // 取法：先查**函数类型字典**里的现成条目 ✓；没有再看它是不是 Python 函数 ✓（是则用 `code()`
        // 合成 `__name__`／`__qualname__` ✓ —— 与 `method_repr`（第 269 轮 ✓）同一口径 ✓）。
        "__qualname__" | "__name__" | "__doc__" => {
            let function = object.function();
            // **生成器方法的 `__doc__`**（round 96）：参照的 `g.__next__.__doc__` 是
            // `'Implement next(self).'` ✓（官方 `test_genexps` 的 doctest 钉着 ✗ —— 先前落到
            // 内建函数的空 `__doc__` ⇒ 给 `None`/`''` 都不对 ✗）。本层生成器方法都是同一个内建
            // 函数对象（名字 `generator` ✓、绑定实例是 generator ✓）⇒ 按这条判据给参照文案 ✓。
            if name == "__doc__" {
                let function_type = unsafe { function.as_ref() }.ty();
                if Some(function_type) == instance.hot_type(HotId::BuiltinFunctionOrMethod) {
                    // SAFETY: 类型身份刚确认。
                    let builtin = unsafe { &*function.as_ptr().cast::<BuiltinFunctionObject>() };
                    if builtin.name() == "__next__" {
                        let this_type = unsafe { object.this().as_ref() }.ty();
                        if instance.hot_type(HotId::Generator)
                            .is_some_and(|generator| instance.is_subtype(this_type, generator))
                        {
                            return Some(instance.new_str("Implement next(self)."));
                        }
                    }
                }
            }
            // SAFETY: function 由方法对象持有。
            let function_type = unsafe { function.as_ref() }.ty();
            if Some(function_type) == instance.hot_type(HotId::Function) {
                // **`P3-17` 之后函数类型字典里也有了这几格（数据描述符对象 ✓）** ⇒ 不能像先前那样
                // `type_lookup` 直接交出去（会把**描述符对象**当值交出去 ✗）⇒ 走 `function_getattr`
                // 的**值**面（覆盖字段优先 ✓ —— 与 `f.__name__` 同一处真相 ✓）。
                // SAFETY: 刚确认是 Python 函数。
                return unsafe {
                    crate::builtin::function::function_getattr(function.as_ptr(), name, instance)
                };
            }
            // 非 Python 函数（原生绑定方法一类）：退回类型字典里的现成条目 ✓。
            instance
                .type_lookup(function_type, name)
                .map(|found| instance.retain(found))
        }
        "__module__" | "__annotations__" | "__defaults__" | "__kwdefaults__" | "__code__"
        | "__globals__" | "__dict__" | "__type_params__" => {
            let function = object.function();
            // SAFETY: function 由方法对象持有。
            let function_type = unsafe { function.as_ref() }.ty();
            if Some(function_type) == instance.hot_type(HotId::Function) {
                // SAFETY: 刚确认是 Python 函数。
                let from_getattr = unsafe {
                    crate::builtin::function::function_getattr(function.as_ptr(), name, instance)
                };
                if from_getattr.is_some() {
                    return from_getattr;
                }
            }
            // **原生函数的 `__module__`**（task-6／缺口2）：绑定形态（`m = some_native`）也按
            // 来源模块旁表如实报告；未登记 ⇒ 继续走类型字典（既有口径）。
            if name == "__module__" {
                if let Some(module) = instance.builtin_function_module(function) {
                    return Some(instance.new_str(&module));
                }
            }
            instance.type_lookup(function_type, name).map(|found| instance.retain(found))
        }
        _ => None,
    }
}

/// **`staticmethod` 的属性面**（第 346 轮）：`__func__`／`__wrapped__` ✓（与 `classmethod` 同形 ✓）。
pub unsafe fn staticmethod_getattr(
    ptr: *mut Header,
    name: &str,
    instance: &Instance,
) -> Option<NonNull<Header>> {
    // SAFETY: ptr 由槽位契约保证是本类型的存活对象（`staticmethod` 与 `classmethod` 同载荷 ✓）。
    let object = unsafe { &*ptr.cast::<ClassMethodObject>() };
    match name {
        "__func__" | "__wrapped__" => Some(instance.retain(object.function())),
        // **`__isabstractmethod__` 委托底层函数**（round 235；与 `classmethod` 同口径 ✓）。
        "__isabstractmethod__" => Some(
            instance
                .attribute_optional_of(object.function(), "__isabstractmethod__")
                .ok()
                .flatten()
                .unwrap_or_else(|| instance.retain(instance.singletons().boolean(false))),
        ),
        _ => wrapper_delegate(instance, object.function(), name),
    }
}

impl ClassMethodObject {
    /// 见 [`TupleObject::slots`]。
    pub fn slots() -> Slots {
        Slots::new(Self::dealloc)
            .with_traverse(classmethod_traverse)
            .with_clear(classmethod_clear)
            // **`repr` 形照参照** ✓（task-22：`<classmethod(<function …>)>` ✓）。
            .with_repr(classmethod_repr)
    }

    /// 被包起来的对象（**借用**）。
    pub fn function(&self) -> NonNull<Header> {
        self.function
    }
}

/// **弱引用目标格**（round 59）：`Cell<Option<NonNull<Header>>>` 的薄包装。
///
/// 为什么包：`gc_field_coverage` 的静态检查要求"持引用的字段"被 traverse／clear 覆盖；
/// 弱引用**不持引用**（不是 GC 边）⇒ 需要让那条检查**看不见**这个字段 ✓（同时名字也自解释 ✓）。
pub struct WeakTarget(Cell<Option<NonNull<Header>>>);

impl WeakTarget {
    /// 从目标建立（**不持有引用** ✓）。
    pub fn new(target: NonNull<Header>) -> Self {
        Self(Cell::new(Some(target)))
    }

    /// 读目标（`None` ⇒ 已死）。
    pub fn get(&self) -> Option<NonNull<Header>> {
        self.0.get()
    }

    /// 置死（**不碰目标内存** ✓）。
    pub fn clear(&self) {
        self.0.set(None);
    }
}

py_object! {
    /// **`_weakref.ref`**（round 59 起是**真弱引用** ✓）：
    /// 目标**不持有引用**（`Cell<Option<…>>`，目标释放时置 `None` ✓）；
    /// 回调**持有强引用**（`None` ⇒ 没有回调 ✓）。
    ///
    /// 先前是**强引用** ✗ ⇒ 目标永不回收 ⇒ `WeakKeyDictionary`／`WeakValueDictionary`／`WeakSet`
    /// 里的条目永不清理 ⇒ 循环里**无界增长**（`test_weakref` 的 `check_len_race` 200 s＋、
    /// `test_weakref` 整体超时 ✓）。真正的弱语义见 `Instance::weakrefs` 与
    /// `invalidate_weakrefs`（round 59）。
    pub struct WeakRefObject {
        /// 目标（**弱**：不持有引用；目标一释放就置 `None` ✓）。
        ///
        /// 用 [`WeakTarget`] 包一层：**静态检查**（`OM-40`／`OM-20` ②）只该盯"持引用的字段"，
        /// 弱引用不是 GC 边 ⇒ 不能要求 traverse／clear 覆盖它 ✓（包一层也让这条口径**可读** ✓）。
        weak_target: WeakTarget,
        /// 回调（**强引用**；目标释放时以本弱引用为实参调用一次 ✓）。
        callback: RefCell<Option<NonNull<Header>>>,
        /// **哈希缓存**（round 59，给内建 `hash()`／删键用）：目标活着时算过一次就记下 ✓。
        hash: Cell<Option<i64>>,
        /// **字典键哈希缓存**（round 59，给 `key_hash` 用；与 `hash` 是**两套口径**、不能混 ✓）：
        /// 缓存的是 `key_hash` 的原始 u64 ⇒ 死引用当字典键时查找／删除的桶位仍一致 ✓。
        key_hash: Cell<Option<u64>>,
    }
}

impl WeakRefObject {
    /// 见 [`TupleObject::slots`]。
    pub fn slots() -> Slots {
        Slots::new(Self::dealloc)
            .with_traverse(weakref_traverse)
            .with_clear(weakref_clear)
            .with_call(weakref_call)
    }

    /// 目标（**弱**：`None` ⇒ 目标已释放 ✓）。
    pub fn target(&self) -> Option<NonNull<Header>> {
        self.weak_target.get()
    }

    /// 回调（**借用**）。
    pub fn callback(&self) -> Option<NonNull<Header>> {
        *self.callback.borrow()
    }

    /// 取出回调（**所有权转移**：字段清空 ✓ —— 回调只触发一次 ✓）。
    pub fn take_callback(&self) -> Option<NonNull<Header>> {
        self.callback.borrow_mut().take()
    }

    /// 目标已释放：置 `None`（**不碰目标内存** ✓）。
    pub fn mark_dead(&self) {
        self.weak_target.clear();
    }
}

// **手写** ✓（第 158／160／161 轮的教训 ✓：机械改名会留下错误强转 ✗，而 GC 静态检查**只查结构** ✓）。
