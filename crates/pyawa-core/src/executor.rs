//! 执行器：`SPEC-bytecode.md` §10 的**起步指令集**（`BC-49`）。
//!
//! **本片覆盖到哪**（其余一律返回 [`ExecError::NotImplemented`]，**不静默跳过**）：
//!
//! - 常量与局部：`RESUME`、`NOP`、`LOAD_CONST`、`LOAD_FAST`、`LOAD_FAST_CHECK`、
//!   `STORE_FAST`、`DELETE_FAST`、`POP_TOP`
//! - 运算符：`BINARY_OP`（只做整数能做的几项，见下）、`UNARY_NEGATIVE`、`UNARY_NOT`、
//!   `UNARY_INVERT`、`TO_BOOL`、`COMPARE_OP`（六元组，顺序取自 `opcode.cmp_op`）、`IS_OP`
//! - 控制流：`JUMP_FORWARD`、`JUMP_BACKWARD`、`JUMP_BACKWARD_NO_INTERRUPT`、
//!   `POP_JUMP_IF_TRUE`／`_FALSE`／`_NONE`／`_NOT_NONE`（目标按 **`BC-55`** 算）
//! - 返回：`RETURN_VALUE`
//!
//! **尚未接线**：`FOR_ITER`（要迭代器协议）、调用、容器、属性与下标、异常、生成器。
//!
//! **一处临时口径**（`OM-11` 的槽位接线后应改走协议）：判定"这是不是整数"按**类型身份**，
//! 不走协议。`TS-40` 的 `bool ⊂ int` **已接线**：`True + 1` 算 2、`-True` 算 −1
//! （两种载荷分开读，布局不同，不能互相强转）。
//!
//! 整数的**值域**：**任意精度**（`TS-45`／`P1-11` 已落地）——单例表只决定"内联还是分配"，
//! **不是**值域。历史上这里有"结果必须落在单例区间内"的说法，已随 `P1-11` 作废。

pub(crate) use core::cell::{Cell, RefCell};
pub(crate) use core::ptr::NonNull;
pub(crate) use crate::HotId;

pub(crate) use crate::code::CodeObject;
pub(crate) use crate::bigint::IntValue;
pub(crate) use crate::decode::{parse_exception_table, DecodeError, Decoder, Instruction};
pub(crate) use crate::frame::{Frame, FrameError};
pub use crate::executor::subscript::*;
pub use crate::executor::call::*;
pub use crate::executor::arithmetic::*;
pub use crate::executor::attribute::*;
pub use crate::executor::import::*;
pub(crate) use crate::executor::message::*;
pub use crate::executor::values::*;
pub(crate) use crate::executor::ctrls::*;
pub use crate::executor::runtime::*;
pub(crate) use crate::executor::format::*;
pub(crate) use crate::executor::iter_advance::*;
pub use crate::executor::iter::*;
pub use crate::executor::protocol::*;
pub(crate) use crate::header::Header;
pub(crate) use crate::instance::Instance;
pub(crate) use crate::type_object::TypeObject;
pub(crate) use crate::opcode;
pub(crate) use crate::refcount::{Owned, PyRef};
pub(crate) use crate::builtin_objects::{
    AsendObject, BoolObject, ExceptionObject,
    GeneratorObject, MethodObject, DictObject, FloatObject, FunctionObject,
    IntObject, ListObject, SetObject, StrObject, TupleObject,
};
pub(crate) use crate::singleton::{SMALL_INT_MAX, SMALL_INT_MIN};
pub(crate) use crate::value::Value;

/// `execute` 的两种收尾（生成器要把"让出"与"返回"分开）。
pub enum ExecOutcome<'a> {
    /// 正常返回一个值。
    Returned(Value<'a>),
    /// **让出**一个值（生成器挂起：值栈已在帧的恢复点里，`BC-47`）。
    Yielded(NonNull<Header>),
}

/// 单条指令的结果。
enum Step<'a> {
    Continue,
    Return(Value<'a>),
    Yield(NonNull<Header>),
}

/// 执行失败的形态。
///
/// **不再 `Clone`**（阶段 2/A）：`Raised` 携带一份**拥有**的异常引用（[`RaiseRef`]），
/// 裸克隆会复制所有权 ⇒ 只允许 move；`PartialEq` 按异常指针比较。
#[derive(Debug, PartialEq, Eq)]
pub enum ExecError {
    /// 解码失败（`BC-32`…`BC-36`）。
    Decode(DecodeError),
    /// 帧操作失败（`BC-43`：值栈越界等）。
    Frame(FrameError),
    /// 指令还没接线（`BC-49` 的全表随 M2 补齐）。
    NotImplemented { opcode: u8 },
    /// 本实例被请求中断（`AB-5`①：宿主 `pa_interrupt` ⇒ 执行类函数返回 `PA_ERR_INTERRUPT`）。
    Interrupted,
    /// 指令接线了，但这个形态／类型还没接线（协议槽位、大整数、容器……）。
    Unsupported { opcode: u8, what: &'static str },
    /// 读到未绑定的局部槽（CPython 的 `UnboundLocalError` 时机）。
    UnboundLocal { slot: usize },
    /// 抛出了一个 Python 异常（**异常对象由实例的 `pending_exception` 保活**）。
    ///
    /// `BC-60` ②：异常状态按实例存。`exception` 是**拥有一份引用**的 RAII 守卫
    /// （[`crate::raise_guard::RaiseRef`]）：`Drop` 自动按"丢弃"归还（还 `Err` 那份，若
    /// `pending` 仍指向它则一并清槽）⇒ **忘记处理也不会泄漏**；显式消费走
    /// `into_pending()`／`discard()`。
    Raised { exception: crate::raise_guard::RaiseRef },
    /// 码元跑完却没有 `RETURN_VALUE`（码元一定被改坏了）。
    FellOffEnd,
    /// **显式帧栈（`PLAN §12.22` S2）**：字节码 `CALL` 的目标是脚本函数 ⇒ `call_callable`
    /// 已把帧**准备完毕**（参数绑定／`f_back`／`enter_call` 都记过）却没跑函数体；这个错误
    /// 把帧交回 [`execute`] 的驱动循环去压栈（脚本调用因此**不吃原生栈**）。
    ///
    /// **只在 `execute` 里被消费**：其它任何地方看到它都说明代码路径错了（不该被当作机器错误）。
    DeferredScriptCall {
        frame: NonNull<Header>,
        /// **A-4 P2**：`Some` ⇒ 子帧返回值忽略、CALL 的结果是这个预计算对象（类实例化的实例）；
        /// `None` ⇒ 子帧返回值就是 CALL 结果（实例 `__call__` 或普通脚本调用/S2）。
        /// **所有权**：本变体持有它，消费方（`execute_stack`）负责归还。
        result_override: Option<NonNull<Header>>,
        /// **A-4 P3**：`Some` ⇒ 这是 `next(obj, default)` 的 `__next__`；子帧正常返回 ⇒ 结果即
        /// CALL 结果；子帧抛 `StopIteration` ⇒ 吞掉该异常、CALL 结果是这个 `default`。
        /// **所有权**：本变体持有它，消费方（`execute_stack`）负责归还。
        next_default: Option<NonNull<Header>>,
        /// **A-4 P4**：`Some(protocol)` ⇒ 这是 `repr(obj)`／`str(obj)` 的文本 dunder；子帧返回值
        /// 必须是 `str`（否则 `TypeError: <label> returned non-string (type …)`），并作为 CALL 结果。
        text_label: Option<crate::frame::TextProtocol>,
        /// **A-4 P4b-2**：`true` ⇒ 这是 A-1 `repr` worklist 里的元素 `__repr__` 子帧；返回后
        /// 由驱动用父帧 `Suspension.repr_plan` 续跑整个容器（不是 CALL 的最终结果）。
        native_child: bool,
    },
    /// **A-2a（`yield from` 显式委托）**：字节码 `SEND` 命中的是**生成器** ⇒ 把内层生成器帧
    /// 作为**委托帧**压进同一个 [`execute`] 驱动栈（不再 `resume_generator → execute` 递归，
    /// 深链因此不吃 D1 原生预算）。
    ///
    /// `generator`／`sent` 都是**新引用**（`SEND` 交接给委托帧；消费方负责归还）；
    /// `return_target` 是内层 `return` 时父帧要跳到的 `END_SEND` 码元位置。
    /// **只在 `execute_stack` 里被消费**（同 `DeferredScriptCall` 口径：不该被当作机器错误）。
    DeferredGeneratorSend {
        generator: NonNull<Header>,
        sent: NonNull<Header>,
        return_target: usize,
    },
    /// **A-4 P3c**：`FOR_ITER` 命中生成器 ⇒ 生成器帧作为**委托帧**压进同一 `execute_stack`
    /// （不再 `resume_generator → execute`）。`generator`／`sent` 都是**新引用**。
    DeferredGeneratorIter {
        generator: NonNull<Header>,
        sent: NonNull<Header>,
        jump_target: usize,
    },
    /// **A-4 P3c**：`next(gen)`／`next(gen, default)` 命中生成器 ⇒ 同上，完成语义是 `Next`。
    /// `default` 是**新引用**（无 default 为 `None`）。
    DeferredGeneratorNext {
        generator: NonNull<Header>,
        sent: NonNull<Header>,
        default: Option<NonNull<Header>>,
    },
    /// **A-4 P0（round 297）· 挂起内核**：某条 opcode 在 `frame.suspension` 授权区间内需要调用
    /// **用户 Python 函数** ⇒ `call_callable` 已把帧**准备完毕**（参数绑定／`f_back`／`enter_call`
    /// 都记过）却没跑函数体；这个错误把帧交回 [`execute_stack`] 压栈。
    ///
    /// 与 [`ExecError::DeferredScriptCall`]（S2 字节码 CALL）的区别：后者是"CALL 指令整体完成"，
    /// 返回值直接进父帧值栈；本变体是**父帧 opcode 挂起**，子帧返回值要进父帧续点的 `memo`
    /// 并把 decoder 回卷到挂起指令重放（见 [`crate::frame::Suspension`]）。
    /// **只在 `execute_stack` 里被消费**（不该被当作机器错误）。
    SuspendScriptCall { frame: NonNull<Header> },
}

impl From<DecodeError> for ExecError {
    fn from(error: DecodeError) -> Self {
        ExecError::Decode(error)
    }
}

impl From<FrameError> for ExecError {
    fn from(error: FrameError) -> Self {
        ExecError::Frame(error)
    }
}

/// 把返回值从"栈上的裸引用"转成 [`Value`]：单例落回内联表示，其余包成守卫。
fn value_from_raw<'a>(instance: &'a Instance, raw: NonNull<Header>) -> Value<'a> {
    // SAFETY: raw 是刚出栈的新引用，对象存活。
    let ty = unsafe { raw.as_ref() }.ty();
    let singletons = instance.singletons();
    if ty == singletons.none_type() {
        release(instance, raw);
        return Value::None;
    }
    if ty == singletons.bool_type() {
        // SAFETY: 类型身份已确认。
        let value = unsafe { &*raw.as_ptr().cast::<BoolObject>() }.value;
        release(instance, raw);
        return Value::Bool(value);
    }
    if ty == singletons.int_type() {
        // SAFETY: 同上。
        let payload = unsafe { &*raw.as_ptr().cast::<IntObject>() }.value.clone();
        if let Some(value) = payload.to_i64() {
            if (SMALL_INT_MIN..=SMALL_INT_MAX).contains(&value) {
                release(instance, raw); // 单例由实例持有，交回我们这份即可
                return Value::small_int(value);
            }
        }
    }
    // SAFETY: 我们持有 raw 的那份新引用，转交给守卫。
    Value::Object(unsafe { PyRef::from_raw(raw, instance) })
}

/// 把一批**新引用**交出去造一个容器对象并压栈。
fn push_container<T: crate::header::PyObject>(
    instance: &Instance,
    frame: &Frame,
    object: T,
) -> Result<(), ExecError> {
    let owned = instance.alloc(object);
    frame.push(owned.into_raw().cast::<Header>())?;
    Ok(())
}

/// 迭代器类型的名字（**照探测表取**；`str` 的迭代器在这台机器上叫 `str_ascii_iterator`）。
pub(crate) const ITERATOR_TYPE_NAMES: [&str; 36] = [
    // **`reversed`** ✓（第 727 轮）：通用反向迭代器（序列协议 ✓）。
    "reversed",
    "tuple_iterator",
    "list_iterator",
    "str_ascii_iterator",
    "bytes_iterator",
    // **`bytearray` 的迭代器** ✓（第 644 轮）：它一直是**真迭代器类型**（`IteratorObject` 槽 ✓），
    // 只是**名字表里漏了** ✗ ⇒ `list(bytearray(…))` 落进"没有 `__next__`"那条协议回退 ✓
    //（实测报"这个对象既不是内建迭代器，也没有 `__next__`" ✗）。
    "bytearray_iterator",
    // **`reversed(list)` 的迭代器** ✓（第 227 轮）：`_collections_abc.py:75` 要 `type(iter(reversed([])))` ✓。
    "list_reverseiterator",
    // **`range(<超出 i64 的上限>)`** ✓（第 228 轮）：`_collections_abc.py:77` 要它 ✓。
    "longrange_iterator",
    // **`range()` 的常规迭代器** ✓（第 228 轮）：参照的名字 ✓。
    "range_iterator",
    // **`zip()` 的迭代器** ✓（第 229 轮）：参照的名字也是 `zip` ✓。
    "zip",
    // **`map()`／`filter()` 的迭代器** ✓（`P3-41` round 41：参照的 `map`／`filter` 对象就是迭代器 ✓）。
    "map",
    "filter",
    "dict_keyiterator",
    // **`iter(callable, sentinel)`**（round 85）：参照名 `callable_iterator` ✓。
    "callable_iterator",
    // **序列协议（`__getitem__`）的惰性迭代器**（round 85）：参照名 `iterator` ✓。
    "iterator",
    // **`items()`／`values()` 的迭代器**（round 119）：照参照应有真迭代器类型 ✓
    //（先前视图迭代交的是快照 list_iterator ✗ ⇒ 迭代中改键不报 RuntimeError ✗）。
    "dict_itemiterator",
    "dict_valueiterator",
    "set_iterator",
    // `itertools` 的（Pyawa 专有类型，`SPEC-c-modules.md` §5.2.6）
    "count",
    "repeat",
    "islice",
    "chain",
    "takewhile",
    "dropwhile",
    "filterfalse",
    "accumulate",
    "starmap",
    "cycle",
    "pairwise",
    "batched",
    "zip_longest",
    "compress",
    "combinations",
    "combinations_with_replacement",
    "permutations",
    "product",
];

/// **有专用推进分支的迭代器类型名**（round 249 性能，A2-4；从 `instance::misc` 移来 ⇒ 一处真相）：
/// 建类型时按"首个登记"名字标能力位 `DEDICATED_ITERATOR_TYPE` ⇒ `advance_iterator` 每轮一次位测 ✓。
pub(crate) const DEDICATED_ITERATOR_TYPE_NAMES: &[&str] = &[
    "list_reverseiterator",
    "reversed",
    "count",
    "repeat",
    "islice",
    "range_iterator",
    "longrange_iterator",
    "product",
    "permutations",
    "compress",
    "combinations",
    "combinations_with_replacement",
    "zip",
    "map",
    "filter",
    "zip_longest",
    "pairwise",
    "batched",
    "cycle",
    "accumulate",
    "starmap",
    "takewhile",
    "dropwhile",
    "filterfalse",
    "chain",
];

/// 属性查找的结果。
pub(crate) enum Attribute {
    /// 一个**新引用**（`OM-11` 的 `getattr` 槽交出来的，直接压栈即可）。
    Owned(NonNull<Header>),
    /// 一个普通值（**借用**的裸引用）。
    Value(NonNull<Header>),
    /// 类型字典里查到的是函数 ⇒ 取方法：函数 ＋ 要绑的 `self`（都是**借用**）。
    Method {
        /// 函数对象（由类型字典持有）。
        function: NonNull<Header>,
        /// 要绑上去的实例。
        this: NonNull<Header>,
    },
}

/// **`super` 的属性查找** ✓（第 233 轮）：在 `__self__` 的 MRO 上、**定义类之后**找 ✓。
///
/// **`__new__` 的 `__self__` 是类对象**（task-6 ✓）：参照的 `super.__getattribute__` 用**该类自己的
/// `tp_mro`**（`PyType_Check(obj) ⇒ ((PyTypeObject *)obj)->tp_mro`），**不是**元类的 MRO ✗ ——
/// 先前一律 `type_of(__self__)` ⇒ `__new__` 里的零参 `super().__new__(cls)` 会去 `[type, object]` 上找
/// （拿到 `type.__new__` 后按类当命名空间调 ⇒ 报"至少要 3 个实参"✗，模块级类也一样）。
///
/// 函数 ⇒ 绑到 `__self__`（与实例方法同款 ✓）；其余 ⇒ 原样给（**如实说** ✗：描述符的 `__get__` 随后补 ✓）。
pub(crate) fn super_lookup(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Result<Option<Attribute>, ExecError> {
    // SAFETY: object 是存活的 super 对象（载荷是 `AttributeObject` ✓）。
    let attrs = unsafe { &*object.as_ptr().cast::<crate::builtin_objects::AttributeObject>() };
    let Some(dict) = attrs.attributes() else {
        return Ok(None);
    };
    let Some(thisclass) = instance.dict_get(dict, "__thisclass__") else {
        return Ok(None);
    };
    let Some(this) = instance.dict_get(dict, "__self__") else {
        return Ok(None);
    };
    // **`__new__` 的 `__self__` 是类对象**（类体里的 `__new__` 被包成 staticmethod ⇒ 第一个实参是类）：
    // 参照的 `super.__getattribute__` 对类对象用它的**自己的 `tp_mro`** ✓
    //（`PyType_Check(obj) ⇒ ((PyTypeObject *)obj)->tp_mro`），否则用 `type(__self__)` 的 MRO ——
    // 本层先只对 `__new__` 放开 ✗：`__init_subclass__` 这类**隐式 classmethod** 的类对象 `super()`
    // 若也改走自己的 MRO，会命中 `generic_init_subclass_native` 的简化条件（`params.is_empty()` 一律报
    // `Cannot inherit from plain Generic`）⇒ `import typing` 当场红 ✗ —— 那一格（`builtin/typing.rs`）
    // 不在本任务写域，待它按参照的 `Generic in cls.__bases__`／`__orig_bases__` 口径对齐后再放开。
    // **`__self__` 是类对象时用它的 `tp_mro`** ✓（round 65，参照 `super_getattro`：
    // `PyType_Check(obj) ⇒ ((PyTypeObject *)obj)->tp_mro`）。先前只对 `__new__` 放开 ✗；
    // 隐式 classmethod（`__init_subclass__` 一族，`cls` 就是**正在创建的类**）也走这条 ⇒
    // 零参 `super()` 必须看**那个类自己的 MRO**（`class A(Left, Middle, Right)` 的菱形链
    // 才会从 `Middle` 走到 `Right` ✓；否则只看 `Middle.mro()`＝`[Middle, object]` ⇒ 跳过 `Right` ✗，
    // `test_subclassinit.test_init_subclass_diamond` 实测 `['middle']` ✗）。
    let stop = thisclass.cast::<TypeObject>();
    // **`__self__` 是类对象时用它的 `tp_mro`** ✓（参照 `super_getattro`：`PyType_Check(obj) ⇒
    // ((PyTypeObject *)obj)->tp_mro`）—— 本层**只对 `__new__` 放开** ✗（round 65 试过全面放开，
    // ⇒ 隐式 classmethod 的零参 `super()` 改走"类自己的 MRO"后 `import typing` 红：
    // `Protocol.__init_subclass__` 链与 `generic_init_subclass_native` 的简化判断互相踩 ✗。
    // 已回退；菱形 `__init_subclass__` 的次序（`test_subclassinit.test_init_subclass_diamond`）
    // 留作 typing 那格按参照对齐后再修 ✓）。
    let this_type = if (name == "__new__" || name == "__init_subclass__")
        && instance.is_type_object(this)
    {
        // **`__init_subclass__` 也是隐式 classmethod**（round 68 试）：`cls` 就是**正在创建的类** ⇒
        // 零参 `super()` 必须看**那个类自己的 MRO** ✓（`test_subclassinit.test_init_subclass_diamond` ✓）。
        this.cast::<TypeObject>()
    } else {
        instance.type_of(this)
    };
    // SAFETY: this_type 由注册表持有。
    let mro = unsafe { this_type.as_ref() }.mro();
    // **定义类不在被查的 MRO 里** ✓ ⇒ **整条 MRO 都算数** ✓（第 234 轮实测的形态 ✓）：
    // `ABCMeta.__new__` 里的 `super()` ⇒ `super(ABCMeta, ABCMeta)` ✓ —— `ABCMeta` 是**元类自己** ✓，
    // 它**不在** `type(ABCMeta).__mro__`（＝`[type, object]`）里 ✗ ⇒ 若仍要求"跳过定义类" ⇒
    // 永远跳不过去 ⇒ 报 `'super' object has no attribute '__new__'` ✗。
    let stop_in_mro = mro.iter().any(|entry| *entry == stop);
    let mut after = !stop_in_mro;
    for entry in mro {
        if after {
            let entry_name = unsafe { entry.as_ref() }.name();
            let resolved_new = instance.type_lookup(entry, name);
            let object_default_new = instance.hot_type(HotId::Object)
                .and_then(|ty| instance.type_lookup(ty, "__new__"));
            // 判据（第 608 轮修 ✓）：**该条目自己有 `new` 槽** ✓ 且（查不到 ✓ 或查到的就是 `object` 层默认 ✓）
            // ⇒ 用**该条目**的槽 ✓；**排除 `object`／`type`** ✗（对它们桥接会波及元类建类 ✓ —— 第 607 轮那条红的来源 ✓）。
            if name == "__new__"
                && entry_name != "object"
                && entry_name != "type"
                && unsafe { entry.as_ref() }.slots().new.is_some()
                && (resolved_new.is_none() || resolved_new == object_default_new)
            {
                if let Some(bridge) = crate::builtin_objects::new_bridge_function(instance) {
                    return Ok(Some(Attribute::Method {
                        function: bridge,
                        this: entry.cast::<Header>(),
                    }));
                }
            }
            if let Some((owner, found)) = instance.type_lookup_owner(entry, name) {
                // **只认"本条目自己定义的"** ✓（task-24 尾件真 bug 修 ✗）：`type_lookup(entry, name)` 会把
                // **该条目祖先**（尤其 `object` 的默认实现 `__init__`／`__new__`）提前拉进来 ✗ ——
                // 于是 `super()` 沿 MRO 走到**第一个中间基类**就命中 `object` 的默认 ⇒ **跳过真正的下一层** ✗。
                // 实测 `class _SpecialGenericAlias(_NotIterable, _BaseGenericAlias)` 的
                // `super().__init__(origin, inst=inst, name=name)` 落到了 `object.__init__` ⇒ `_name` 没设 ⇒
                // `AttributeError: _name` ✓（`Lib/typing.py` 的 `ByteString = _DeprecatedGenericAlias(...)` 就卡这 ✓）。
                if owner != entry {
                    continue;
                }
                // **两族都要绑** ✓（第 106 轮真 bug 修 ✗）：先前只认 `function` ✗ —— **原生方法**
                // （`builtin_function_or_method` ✓，如 `dict.__init__` ✓）被原样交出 ⇒ 调用时没有
                // `self` ✗（`Lib/enum.py` 的 `EnumDict.__init__` 里那句 `super().__init__()` 同型 ✓）。
                let found_type = instance.type_of(found);
                // **兜底：`__new__` 落到"默认实现"时，去 `self`（是类 ✓）自己的 MRO 里找内建条目** ✓
                //（第 611 轮 ✓）。为什么需要 ✗：`super(N, cls).__new__(cls, value)` 要找到 **`int` 的 `new` 槽** ✓，
                // 而主路按 `type_of(this)`（＝`type` ✗）走 ⇒ 只会拿到 `type.__new__`／`object.__new__` ✗
                //（实测报"`type.__new__` 至少要 3 个实参" ✓，`re/_constants.py:70` 同型 ✓）。
                // **为什么只认"内建条目"** ✓：Python 定义的类（`has_generic_allocation()` ✓，如 `ABCMeta` ✓）
                // 不该在这里被桥接 ✗ —— 那正是第 607/608 轮把 `meta_path_shapes` 打红的那条路 ✓。
                if name == "__new__"
                    && (Some(found)
                        == instance.hot_type(HotId::Object)
                            .and_then(|ty| instance.type_lookup(ty, "__new__"))
                        || Some(found)
                            == instance.hot_type(HotId::Type)
                                .and_then(|ty| instance.type_lookup(ty, "__new__")))
                    && instance.is_type_object(this)
                {
                    // SAFETY: this 是存活类对象，由注册表持有。
                    for candidate in unsafe { this.cast::<TypeObject>().as_ref() }.mro() {
                        // SAFETY: candidate 由注册表持有。
                        let candidate_ref = unsafe { candidate.as_ref() };
                        if candidate_ref.name() == "object" || candidate_ref.name() == "type" {
                            continue;
                        }
                        if candidate_ref.has_generic_allocation() {
                            continue;
                        }
                        if candidate_ref.slots().new.is_none() {
                            continue;
                        }
                        if let Some(bridge) = crate::builtin_objects::new_bridge_function(instance) {
                            return Ok(Some(Attribute::Method {
                                function: bridge,
                                this: candidate.cast::<Header>(),
                            }));
                        }
                    }
                }
                // **`staticmethod`／`classmethod` 是描述符** ✓（task-6 连带修 ✗）：`__self__` 是类对象时，
                // 上面按"该类自己的 MRO"查（task-6）会走到**父类 Python 定义**的 `__new__`／classmethod
                // ⇒ 类字典里存的是**包装对象** ✓，参照的 `super().__getattribute__` 走 `__get__` 解包 ✓
                //（先前一律按元类 MRO 查、走不到这一格 ⇒ 漏着没暴露；真 `_collections_abc` 的
                // `_DeprecateByteStringMeta.__new__` 当场报 `'staticmethod' object is not callable` ✗）。
                if Some(found_type) == instance.hot_type(HotId::StaticMethod) {
                    // SAFETY: 类型身份刚确认 ⇒ 载荷是 `StaticMethodObject`。
                    let inner = unsafe {
                        &*found.as_ptr().cast::<crate::builtin_objects::StaticMethodObject>()
                    }
                    .function();
                    // `staticmethod.__get__` 不绑 `self` ⇒ 交**裸函数**（`LOAD_ATTR` 的方法位会补 NULL 槽）。
                    return Ok(Some(Attribute::Value(inner)));
                }
                if Some(found_type) == instance.hot_type(HotId::ClassMethod) {
                    // SAFETY: 类型身份刚确认 ⇒ 载荷是 `ClassMethodObject`。
                    let inner = unsafe {
                        &*found.as_ptr().cast::<crate::builtin_objects::ClassMethodObject>()
                    }
                    .function();
                    // 参照口径：`classmethod.__get__` 绑**类**（实例语境绑 `type(self)`）。
                    let bound = if instance.is_type_object(this) {
                        this
                    } else {
                        instance.type_of(this).cast::<Header>()
                    };
                    return Ok(Some(Attribute::Method {
                        function: inner,
                        this: bound,
                    }));
                }
                // **`__new__` 是 staticmethod 语义**（round 235 真 bug 修 ✗）：参照的
                // `object.__new__`／`type.__new__` 在类字典里是**静态**的 ⇒ `super().__new__(cls)`
                // 只传 `cls` 一个实参 ✓。先前走下面那条"内建方法一律绑 self"✗ ⇒ 多绑一份
                // ⇒ `object.__new__()` 收到 `(this, cls)` 两个 ⇒
                // `TypeError: object.__new__() takes exactly one argument …，实际给了 1 个`（原文计数也错 ✗；
                // `test_abc.TestABC.test_all_new_methods_are_called` 的 `super().__new__(cls)` ✓）。
                if name == "__new__" && found_type == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记") {
                    return Ok(Some(Attribute::Value(found)));
                }
                if found_type == instance.hot_type(HotId::Function).expect("function 已登记")
                    || found_type == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记")
                {
                    return Ok(Some(Attribute::Method {
                        function: found,
                        this,
                    }));
                }
                // **描述符协议**（`P3-29` 连带修 ✗）：MRO 上取到的属性若其类型有 `__get__`
                // （`property` 是最常见的一种），参照的 `super.__getattribute__` 要调它 ✓
                // —— 先前**直接交属性对象本身** ✗ ⇒ `Lib/socket.py` 的
                // `@property def family(self): return _intenum_converter(super().family, …)`
                // 拿到 `property` 对象 ⇒ `super().family == AF_INET` 为假／数值运算报 TypeError ✗。
                // 函数／内建方法／staticmethod／classmethod 已在上面的分支处理掉 ✓ ⇒ 这里只处理其余。
                if let Some(get) = instance.type_lookup(found_type, "__get__") {
                    let owner = if instance.is_type_object(this) {
                        this
                    } else {
                        instance.type_of(this).cast::<Header>()
                    };
                    // 实参是**借用**（`call_callable` 只借不接管）⇒ 各 retain 一份。
                    // SAFETY: this／owner 都是存活对象（注册表或实例持有）。
                    unsafe {
                        instance.incref_object(this.as_ptr());
                        instance.incref_object(owner.as_ptr());
                    }
                    let result = crate::executor::call::call_callable(
                        instance,
                        get,
                        Some(found),
                        vec![this, owner],
                        Vec::new(),
                        0,
                    )?;
                    return Ok(Some(Attribute::Value(result)));
                }
                return Ok(Some(Attribute::Value(found)));
            }
        }
        // **`super().__prepare__`**（round 84）：`type.__prepare__` 是本层在属性通道里
        // **特殊名分支**实现的（不在 `type` 的类型字典里 ✓）⇒ `super` 沿 MRO 查字典永远找不到它 ✗
        // ⇒ 元类方法里的 `super().__prepare__(*args, **kwds)` 报 `AttributeError` ✗
        //（`test_metaclass` 的 doctest 钉住 ✓）。这里补一格：走到内建 `type` 条目时交回
        // **默认实现**（参数忽略、给空 dict ✓）。
        if name == "__prepare__" && unsafe { entry.as_ref() }.name() == "type" {
            let method_type = instance.hot_type(HotId::BuiltinFunctionOrMethod)
                .expect("builtin_function_or_method 在引导期已登记");
            let native = instance
                .alloc(crate::builtin_objects::BuiltinFunctionObject::new(
                    method_type,
                    "__prepare__",
                    core::cell::Cell::new(crate::executor::attribute::type_prepare_native),
                ))
                .into_raw()
                .cast::<Header>();
            return Ok(Some(Attribute::Value(native)));
        }
        if entry == stop {
            after = true;
        }
    }
    Ok(None)
}

/// **PEP 562 的模块级 `__getattr__`**（task-24 尾件 ✓）：`from M import name` 与
/// `M.name` 在名字缺失时都要问**模块自己的** `__getattr__` ✓ —— 它在**模块命名空间**里 ✓，
/// **不在**模块类型的 MRO 上 ✗（所以 `attribute_lookup_with_getattr` 那条通道够不着 ✓）。
/// 成功给**新引用**的值 ✓、失败（包括钩子自己抛 `AttributeError` ✓）给 `None` ✓。
///
/// 动因：`Lib/typing.py:3827` 的 `def __getattr__(attr)` 懒建 `Match`／`Pattern` ✓
/// ⇒ 先前 `from typing import Match`（`importlib.metadata` 那 8 个模块 ✓）报
/// `cannot import name 'Match' from 'typing'` ✗。
pub(crate) fn module_getattr_missing(
    instance: &Instance,
    module: NonNull<Header>,
    name: &str,
) -> Option<NonNull<Header>> {
    // **只对模块生效** ✓：用户实例的 `__getattr__` 走**类型 MRO** 那条路 ✓（实例字典里同名键
    // 不该被当钩子调 ✓）。
    if instance.type_name(instance.type_of(module)) != "module" {
        return None;
    }
    let namespace = crate::mounted_instance_dict(instance, module)?;
    let hook = instance.dict_get(namespace, "__getattr__")?;
    let name_object = instance.new_str(name);
    // `call_value` 自己给实参新增引用 ✓ ⇒ 我们这份用完即还 ✓。
    let outcome = crate::executor::call::call_value(instance, hook, &[name_object], &[]);
    instance.release(name_object);
    match outcome {
        Ok(value) => Some(value),
        Err(error) => {
            // **回退调用失败要还异常**（round 256 真泄漏修 ✗）：调用方拿 `None` 后照常报
            // `AttributeError`，这份 `Err(Raised)` 不还就每探一次漏一颗 ✓。
            crate::executor::runtime::discard_error(instance, &error);
            None
        }
    }
}

/// **经 `fs` 域把一个文件读成文本**（`IM-15`：I/O 一律走能力域 ✓，本层不碰平台 ✓ `CX-4`）。
pub(crate) fn read_file_through_fs(instance: &Instance, path: &[u8]) -> Option<String> {
    let handle = instance
        .fs_open(path, pyawa_capabilities::fs::open_flag::RDONLY, 0)
        .ok()?;
    let mut bytes: Vec<u8> = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        match instance.fs_read(handle, &mut buffer) {
            Ok(0) => break,
            Ok(count) => bytes.extend_from_slice(&buffer[..count]),
            Err(_) => {
                crate::executor::runtime::discard_capability_result(instance.fs_close(handle));
                return None;
            }
        }
    }
    crate::executor::runtime::discard_capability_result(instance.fs_close(handle));
    if crate::diag::flag_site!("PYAWA_TRACE_IMPORT") {
        // **诊断** ✓（第 200 轮）：读出多少字节 ✓（好与磁盘上的大小对照 ✗）。
        let path_text = String::from_utf8_lossy(path);
        eprintln!("[读文件] {path_text} ⇒ {} 字节", bytes.len());
    }
    String::from_utf8(bytes).ok()
}

/// **`__build_class__`**：用一个"局部变量是映射"的帧跑**类体**。
///
/// `body` 是类体函数（`MAKE_FUNCTION` 造出来的那个），`namespace` 是类命名空间。
pub(crate) fn run_class_body(
    instance: &Instance,
    body: NonNull<Header>,
    namespace: NonNull<Header>,
) -> Result<(), ExecError> {
    // 类体函数的 code object（`OM-11`：函数持有它）
    // SAFETY: body 由调用方保证存活。
    let body_ref = unsafe { &*body.as_ptr().cast::<FunctionObject>() };
    let code = body_ref.code();
    let globals = body_ref.globals();
    // **类体函数的闭包** ✓（task-24 轮 2 步① ✓）：`def outer(x): class C: y = x` 里
    // 类体读 `x` 走 `LOAD_DEREF` ⇒ 帧必须装上这份 cell ✓（与函数调用同口径 ✓）。
    let closure = function_closure(instance, body);
    let frame = crate::classes::class_body_frame(instance, code, namespace, globals, &closure);
    let frame = crate::Owned::new(frame, instance);
    match execute(instance, &frame)? {
        ExecOutcome::Returned(value) => {
            // 类体正常的收尾：`LOAD_CONST None; RETURN_VALUE`
            let raw = value_into_raw(instance, value);
            release(instance, raw);
            Ok(())
        }
        ExecOutcome::Yielded(_) => Err(ExecError::Unsupported {
            opcode: 0,
            what: "类体不该让出",
        }),
    }
}

/// **`truthiness` 的公开入口**（`TS-40` 的真值口径）。
///
/// stdlib 里需要"按 Python 口径判真值"的模块（`operator.truth`／`not_` 一类）用它 ——
/// **不要**在 stdlib 里另写一份真值规则（那是两处真相，`AGENTS.md` 禁止）。
/// `opcode` 只用于报错时指明来源（照内部那份的用法传即可）。
pub fn truthiness_public(
    instance: &Instance,
    raw: NonNull<Header>,
    opcode: u8,
) -> Result<bool, ExecError> {
    truthiness(instance, raw, opcode)
}

/// 序列重复的安全上限（**如实报 `MemoryError`** 而不是硬扛 ✓）：字符／字节数与元素数分开算 ✓。
pub(crate) const MAX_REPEAT_BYTES: usize = 1 << 26;
pub(crate) const MAX_REPEAT_ITEMS: usize = 1 << 24;

/// **一元运算的公开入口**（`operator.neg`／`pos`／`abs`／`invert`）。
///
/// `symbol` 取 `"-"`／`"+"`／`"abs"`／`"~"`；非整数按**参照实测**的消息报
/// `TypeError: bad operand type for unary -: 'str'`。
pub fn unary_public(
    instance: &Instance,
    operand: NonNull<Header>,
    symbol: &str,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    // **`~bool` 的弃用告警** ✓（round 48；参照 3.14 实测文案 + `DeprecationWarning`，
    // `test_bool.test_math` 的 `assertWarns` 钉住）：结果仍是"底层 int 的按位取反"（`~False` ⇒ -1 ✓），
    // 只是先发一条警告。`~int` 不告警 ✓。
    if symbol == "~"
        && instance.type_of(operand) == instance.singletons().bool_type()
    {
        crate::executor::runtime::warn_deprecation(
            instance,
            "Bitwise inversion '~' on bool is deprecated and will be removed in Python 3.16. \
             This returns the bitwise inversion of the underlying int object and is usually not what \
             you expect from negating a bool. Use the 'not' operator for boolean negation or \
             ~int(x) if you really want the bitwise inversion of the underlying int.",
        );
    }
    if let Some(value) = instance.int_of(operand) {
        // `-`／`+`／`abs`／`~` 全走任意精度（`TS-45`）
        let wide = value.to_bigint();
        let result = match symbol {
            "-" => wide.neg(),
            "+" => wide,
            "abs" => wide.abs(),
            "~" => wide.invert(),
            _ => {
                return Err(ExecError::Unsupported {
                    opcode,
                    what: "unary_public 收到了没见过的一元运算符",
                })
            }
        };
        return Ok(instance.new_int_value(IntValue::from_big(result)));
    }
    // **浮点的一元面**（第 318 轮）：`-1.5`／`+1.5`／`abs(-1.5)` —— 先前落到最后那条
    // `bad operand type for unary -: 'float'` ✗（`Lib/` 里浮点遍地都是 ✓）。
    // SAFETY: operand 由调用方保证存活。
    if unsafe { operand.as_ref() }.ty() == instance.hot_type(HotId::Float).expect("float 已登记") {
        // SAFETY: 类型身份刚确认 ⇒ `FloatObject` 载荷。
        let value = unsafe { &*operand.as_ptr().cast::<FloatObject>() }.value();
        let result = match symbol {
            "-" => -value,
            "+" => value,
            "abs" => value.abs(),
            _ => {
                return Err(ExecError::Unsupported {
                    opcode,
                    what: "unary_public 收到了没见过的一元运算符（浮点）",
                })
            }
        };
        return Ok(instance.new_float(result));
    }
    // **复数的一元面**（task-30）：`-z`／`+z` 给新复数 ✓；`abs(z)` ⇒ `hypot(real, imag)`
    //（**float** ✓，实测 `abs(3+4j) == 5.0` ✓）。
    if let Some((real, imag)) = instance.complex_value(operand) {
        return match symbol {
            "-" => Ok(instance.new_complex(-real, -imag)),
            "+" => Ok(instance.new_complex(real, imag)),
            "abs" => Ok(instance.new_float(real.hypot(imag))),
            _ => Err(ExecError::Unsupported {
                opcode,
                what: "unary_public 收到了没见过的一元运算符（复数）",
            }),
        };
    }
    // **实例的 dunder 面**（第 219 轮；`MS-19`：能力缺口必须修 ✓）：`-obj` ⇒ `__neg__` ✓、
    // `+obj` ⇒ `__pos__` ✓、`abs(obj)` ⇒ `__abs__` ✓、`~obj` ⇒ `__invert__` ✓。
    // 先前实例**一律**落到最后那句 `TypeError` ✗ —— 实测 `Lib/datetime` 族
    // （`bad operand type for unary -: 'timedelta'` ✓）就是这么被挡住的 ✗。
    let dunder = match symbol {
        "-" => "__neg__",
        "+" => "__pos__",
        "abs" => "__abs__",
        "~" => "__invert__",
        _ => "",
    };
    if !dunder.is_empty() {
        // **属性通道统一派发**（用户方法／宿主 `getattr_fn` 都走这里）；`None` ⇒ 没有实现。
        if let Some(result) = crate::executor::protocol::call_protocol_method(instance, operand, dunder, &[])? {
            return Ok(result);
        }
    }
    let name = instance.type_name(instance.type_of(operand));
    let shown = if symbol == "abs" { "abs()" } else { symbol };
    Err(instance.raise_builtin_error(
        "TypeError",
        &format!("bad operand type for unary {shown}: '{name}'"),
    ))
}

/// **集合的四个运算符**（第 102 轮）：`&`（交）／`|`（并）／`-`（差）／`^`（对称差）⇒ **新 `set`** ✓。
///
/// 认元素用 `values_equal`（**值相等** ✓，与 `in` 同一口径 ✓）；`new_set` 接手所有权 ⇒ 每个元素
/// 都要先 `incref` 一份 ✓（`OM-16` ✓）。
pub(crate) fn set_operation(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
    symbol: &str,
) -> Result<NonNull<Header>, ExecError> {
    // SAFETY: 调用方刚核过两边都是 set 族，载荷就是 `SetObject` ✓。
    let left_set = unsafe { &*left.as_ptr().cast::<SetObject>() };
    // SAFETY: 同上。
    let right_set = unsafe { &*right.as_ptr().cast::<SetObject>() };
    let in_right = |value: NonNull<Header>| -> Result<bool, ExecError> {
        Ok(right_set
            .position_of_checked(|item| values_equal(instance, item, value))?
            .is_some())
    };
    let in_left = |value: NonNull<Header>| -> Result<bool, ExecError> {
        Ok(left_set
            .position_of_checked(|item| values_equal(instance, item, value))?
            .is_some())
    };
    let mut items: Vec<NonNull<Header>> = Vec::new();
    let push = |value: NonNull<Header>, items: &mut Vec<NonNull<Header>>| {
        // SAFETY: 值的存活由两侧集合保证；`new_set` 接手那一份。
        unsafe { instance.incref_object(value.as_ptr()) };
        items.push(value);
    };
    // **A-0**：比较可能报 `RecursionError` ⇒ 失败时把已 `incref` 的元素都还掉（别漏引用）。
    let build = (|| -> Result<(), ExecError> {
    match symbol {
        "|" => {
            for index in 0..left_set.len() {
                if let Some(item) = left_set.item(index) {
                    push(item, &mut items);
                }
            }
            for index in 0..right_set.len() {
                if let Some(item) = right_set.item(index) {
                    if !in_left(item)? {
                        push(item, &mut items);
                    }
                }
            }
        }
        "&" => {
            for index in 0..left_set.len() {
                if let Some(item) = left_set.item(index) {
                    if in_right(item)? {
                        push(item, &mut items);
                    }
                }
            }
        }
        "-" => {
            for index in 0..left_set.len() {
                if let Some(item) = left_set.item(index) {
                    if !in_right(item)? {
                        push(item, &mut items);
                    }
                }
            }
        }
        _ => {
            // `^`（对称差）
            for index in 0..left_set.len() {
                if let Some(item) = left_set.item(index) {
                    if !in_right(item)? {
                        push(item, &mut items);
                    }
                }
            }
            for index in 0..right_set.len() {
                if let Some(item) = right_set.item(index) {
                    if !in_left(item)? {
                        push(item, &mut items);
                    }
                }
            }
        }
    }
        Ok(())
    })();
    if let Err(error) = build {
        for value in items {
            // SAFETY: 上面每个元素各 `incref` 了一份。
            unsafe { instance.release_object(value.as_ptr()) };
        }
        return Err(error);
    }
    Ok(instance.new_set(items))
}

/// **通用比较**（`TS-40`）：`int`／`bool`／`str` **按值**比较，其余类型报**参照实测**的
/// `TypeError`（`'<' not supported between instances of 'int' and 'str'`）。
///
/// `operator` 模块的比较族与 `COMPARE_OP` **共用同一份实现**（两处各写一份就是两处真相）。
/// `symbol` 取 `"<"`／`"<="`／`"=="`／`"!="`／`">"`／`">="`（照 `cmp_op` 的名字）。
///
/// **浮点尚未接线**（本层浮点类型还在未落地清单里）⇒ 遇到浮点按"别的类型"处理（报实测消息形）。
/// **取集合元素** ✓（第 205 轮）：`set` 与 `frozenset` **同一载荷** ✓（第 236 轮 ✓）⇒ 两边都认 ✓。
pub(crate) fn set_items_of(instance: &Instance, object: NonNull<Header>) -> Option<Vec<NonNull<Header>>> {
    let ty = instance.type_of(object);
    let is_set = Some(ty) == instance.hot_type(HotId::Set) || Some(ty) == instance.hot_type(HotId::FrozenSet);
    if !is_set {
        return None;
    }
    // SAFETY: 类型身份刚确认 ⇒ 载荷就是 `SetObject` ✓。
    Some(unsafe { &*object.as_ptr().cast::<crate::builtin_objects::SetObject>() }.items().to_vec())
}


// ---- `BC-23` 的边界检查（`TS-10`…`TS-13`） ----

/// 渲染一个标签给消息用：类型对象给名字、二元组给 `外[内]`、
/// **union 标签**给 `Union[成员, 成员]`、其余给 `Any`。
///
/// union 标签形态（`TS-46`／`BC-24`）：元组首项是字符串 `"Union"`、其后是成员标签
/// `("Union", 标签, 标签, …)`——成员递归渲染（类型对象／`"Any"`／嵌套 union／`(外, 内)`）；
/// 首项是**类型对象**的二元素元组**不是** union，仍走 `外[内]`（区分逻辑在
/// `protocol::boundary_accepts`）。
pub(crate) fn render_label(instance: &Instance, label: NonNull<Header>) -> String {
    // SAFETY: label 由常量表持有，存活。
    let label_type = unsafe { label.as_ref() }.ty();
    if label_type == instance.hot_type(HotId::Str).expect("str 已登记") {
        // P3-38 S2c：标签文本走安全口径（内部标签是合法 ASCII ⇒ 旧输出不变；代理 ⇒ 有损，不 panic ✓）
        return instance.text_value(label).unwrap_or_default();
    }
    if is_type_object(instance, label_type) {
        return type_name_of(instance, label.cast::<TypeObject>());
    }
    if label_type == instance.hot_type(HotId::Tuple).expect("tuple 已登记") {
        // SAFETY: 类型身份刚确认。
        let parts = unsafe { &*label.as_ptr().cast::<TupleObject>() };
        // `TS-46`／`BC-24`：union 标签 ⇒ `Union[成员, 成员]`（成员用同一函数递归渲染）。
        if let Some(head) = parts.item(0) {
            // SAFETY: 元组元素存活。
            let head_is_union_marker = unsafe { head.as_ref() }.ty() == instance.hot_type(HotId::Str).expect("str 已登记")
                // P3-38 S2c：合法视图比较（WTF-8 不等于内部 ASCII 标签 ✓，不 panic ✓）
                && instance.text_of(head) == Some("Union");
            if head_is_union_marker {
                let members = (1..parts.len())
                    .filter_map(|index| parts.item(index))
                    .map(|member| render_label(instance, member))
                    .collect::<Vec<_>>();
                return format!("Union[{}]", members.join(", "));
            }
        }
        if parts.len() == 2 {
            return format!(
                "{}[{}]",
                render_label(instance, parts.item(0).expect("下标在范围内")),
                render_label(instance, parts.item(1).expect("下标在范围内"))
            );
        }
    }
    "Any".to_owned()
}

/// 类型对象的 `__name__`。
pub(crate) fn type_name_of(instance: &Instance, ty: NonNull<TypeObject>) -> String {
    let _ = instance;
    // SAFETY: ty 由注册表持有。
    unsafe { ty.as_ref() }.name().to_owned()
}

// ---- **`PEP 604`**：`X | None` 与 union 再 `|`（`NB_OR` 的类型/union 语境） ----

/// `NB_OR` 一侧操作数的**类型/union 语境**视图（参照 3.14 实测口径）。
enum OrOperand {
    /// 类型对象 ⇒ 单成员。
    Type(NonNull<Header>),
    /// `types.UnionType` 实例 ⇒ 其 `__args__` 成员（按书写顺序）。
    Union(Vec<NonNull<Header>>),
    /// `None`。**只有**另一边是类型/union 时才当 `NoneType` 用；`None | None` 仍是 `TypeError`。
    NoneValue,
    /// 其余值（`5` 一类）。只在与 union 再 `|` 时成为成员。
    Other(NonNull<Header>),
}

/// 是 `types.UnionType` 实例 ⇒ 取 `__args__` 的成员表（**借用**，不增减引用）；否则 `None`。
fn union_args_of(instance: &Instance, object: NonNull<Header>) -> Option<Vec<NonNull<Header>>> {
    let union_type = instance.hot_type(HotId::UnionType)?;
    // SAFETY: object 是存活对象；类型身份下面刚比过。
    if unsafe { object.as_ref() }.ty() != union_type {
        return None;
    }
    let mapping = mounted_instance_dict(instance, object)?;
    let args = instance.dict_get(mapping, "__args__")?;
    if instance.type_of(args) != instance.hot_type(HotId::Tuple).expect("tuple 已登记") {
        return None;
    }
    // SAFETY: 上面刚确认过是 `tuple`。
    let tuple = unsafe { &*args.as_ptr().cast::<TupleObject>() };
    Some((0..tuple.len()).filter_map(|index| tuple.item(index)).collect())
}

/// 一侧操作数的视图（`None` 先认，因为它既不是类型对象也不是 union）。
fn or_operand(instance: &Instance, object: NonNull<Header>) -> OrOperand {
    if object == instance.singletons().none() {
        return OrOperand::NoneValue;
    }
    if instance.is_type_object(object) {
        return OrOperand::Type(object);
    }
    match union_args_of(instance, object) {
        Some(members) => OrOperand::Union(members),
        None => OrOperand::Other(object),
    }
}

/// 往 union 成员表里加一项：**去重**（参照对成员按 `==` 去重：`int | int` ⇒ `int`，
/// `(int | int) | str` ⇒ `int | str`）+ 自己持一份引用。
fn push_union_member(
    instance: &Instance,
    members: &mut Vec<NonNull<Header>>,
    member: NonNull<Header>,
) -> Result<(), ExecError> {
    for existing in members.iter() {
        if values_equal_public(instance, *existing, member)? {
            return Ok(());
        }
    }
    instance.retain(member);
    members.push(member);
    Ok(())
}

/// 造一个 `types.UnionType` 实例：成员表按给定顺序进 `__args__`（成员是**新引用**，由本函数接手）。
fn new_union_of(instance: &Instance, members: Vec<NonNull<Header>>) -> NonNull<Header> {
    let union_type = instance.hot_type(HotId::UnionType)
        .unwrap_or_else(|| instance.new_attribute_type("UnionType"));
    let object = instance
        .alloc(crate::builtin_objects::AttributeObject::new(
            union_type,
            RefCell::new(Some(instance.new_dict())),
        ))
        .into_raw()
        .cast::<Header>();
    let args = instance.new_tuple(members);
    // `set_attribute_value` 收**借用** ⇒ 交出去的元组引用随后还掉（字典自己持一份）。
    crate::executor::runtime::discard_exec_result(
        instance,
        instance.set_attribute_value(object, "__args__", args),
    );
    release(instance, args);
    object
}

/// `NB_OR` 的 **`PEP 604`** 分支：`X | None`／`None | X`／union 再 `|`。
///
/// 返回 `None` ⇒ 这一对不该按类型/union 处理（落回算术：`1 | 2`、`int | 5` 的 `TypeError` 照旧）。
/// 参照实测（3.14.4）的规则与顺序：
/// * 类型／union 参与的 `|` ⇒ **扁平** union（`int | str | None` 的 `__args__` 是三项）；
/// * `None` 只在与类型/union 同侧时当 `NoneType` 类用；`None | None` 不是 union；
/// * union 再 `|` 会摊平并**去重**；`(int | str) | 5` 这类 union ＋ 任意值也成成员（参照行为）。
fn pep604_union_or(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
) -> Result<Option<NonNull<Header>>, ExecError> {
    let left_operand = or_operand(instance, left);
    let right_operand = or_operand(instance, right);
    // 先行排除"没有一方是类型/union"与"裸类型/None 对任意值"的组合 ⇒ 那些必须落回算术报 TypeError。
    match (&left_operand, &right_operand) {
        (OrOperand::Type(_), OrOperand::Other(_))
        | (OrOperand::NoneValue, OrOperand::NoneValue)
        | (OrOperand::NoneValue, OrOperand::Other(_))
        | (OrOperand::Other(_), OrOperand::Type(_))
        | (OrOperand::Other(_), OrOperand::NoneValue)
        | (OrOperand::Other(_), OrOperand::Other(_)) => return Ok(None),
        _ => {}
    }
    let mut members: Vec<NonNull<Header>> = Vec::new();
    let fill = (|| -> Result<(), ExecError> {
    for operand in [left_operand, right_operand] {
        match operand {
            OrOperand::NoneValue => {
                // `None` ⇒ `NoneType` 那个**类**（参照 `__args__` 里就是这个类）。
                let none_type = instance.type_value(instance.singletons().none_type());
                push_union_member(instance, &mut members, none_type)?;
                release(instance, none_type);
            }
            OrOperand::Type(label) => push_union_member(instance, &mut members, label)?,
            OrOperand::Union(items) => {
                for item in items {
                    push_union_member(instance, &mut members, item)?;
                }
            }
            OrOperand::Other(value) => push_union_member(instance, &mut members, value)?,
        }
    }
    Ok(())
    })();
    if let Err(error) = fill {
        for member in members {
            instance.release(member);
        }
        return Err(error);
    }
    // 去重后只剩一个成员 ⇒ 就是那个类型本身（参照：`int | int` 给 `int`）。
    if members.len() == 1 {
        return Ok(members.pop());
    }
    Ok(Some(new_union_of(instance, members)))
}

/// **未捕获异常**的宿主诊断文本（`pa_errmsg` 用）：`<类型名>: <str(exception)>`。
///
/// 参照的未捕获报错尾行就是 `str(exception)` 的口径（`MS-8` 比到这一行）⇒ 用首实参的裸内容
/// （`Instance::exception_message_of`）会漏掉 `KeyError` 的 repr 层：参照 `KeyError: 'missing'`、
/// 本层先前给 `KeyError: missing`。`str` 槽的 KeyError 口径在 `builtin_objects::exception_str`
/// 里已有（单实参 ⇒ 实参 repr）⇒ 这里直接复用，**不改**那个实现。
///
/// 形状核对照 `Instance::exception_message_of`（先核 `BaseException` 子类型与载荷大小，再读载荷）：
/// 核不过 ⇒ **只给类型名**（绝不硬读）。`str` 渲染失败也只是退化成类型名。
pub fn exception_uncaught_text(instance: &Instance, exception: NonNull<Header>) -> String {
    // SAFETY: exception 由调用方保证存活。
    let ty = unsafe { exception.as_ref() }.ty();
    // SAFETY: ty 由注册表持有。
    let type_object = unsafe { ty.as_ref() };
    let type_name = type_object.name();
    let is_exception = instance.hot_type(HotId::BaseException)
        .is_none_or(|base| instance.is_subtype(ty, base));
    if !is_exception
        || type_object.instance_size()
            != core::mem::size_of::<crate::builtin_objects::ExceptionObject>()
    {
        return type_name.to_owned();
    }
    // SAFETY: 形状刚核过（与 `exception_message_of` 同一套检查）。
    match unsafe { crate::builtin_objects::exception_str(exception.as_ptr(), instance) } {
        Ok(text) if !text.is_empty() => format!("{type_name}: {text}"),
        _ => type_name.to_owned(),
    }
}

/// **按对象抛**（`_codecs` 的错误处理器要用：`strict_errors` 就是"原样再抛" ✓）。
///
/// 契约与 [`raise`] 同款：调用方交**一份新引用**（`Err(Raised)` 那一份由派发器接手 ✓），
/// 函数内部再为**实例的待处理异常状态**加一份 ✓。
pub fn raise_object_public(instance: &Instance, exception: NonNull<Header>) -> ExecError {
    raise(instance, exception)
}

pub(crate) fn line_at_offset(code: &CodeObject, offset: usize) -> u32 {
    let mut decoder = crate::decode::Decoder::new(code.code());
    let mut ordinal = 0usize;
    while let Ok(Some(instruction)) = decoder.next_instruction() {
        if instruction.offset == offset {
            // **`BC-4` 扩**后行号也可缺失（合成指令）⇒ 缺失时落到 `firstlineno`（与参照的
            // `PyCode_Addr2Line` 对无行条目一致地"不冒充行号"）
            if let Some((Some(line), _, _, _)) = code.positions().get(ordinal) {
                return *line;
            }
            break;
        }
        ordinal += 1;
    }
    code.firstlineno() as u32
}

// ---- `BC-56` 的消息：**逐条实测**（禁止手写近似文本，见 tests/calls.rs 的记录）----

/// 取一个 `str` 对象的文本（关键字实参的名字要用它）。
///
/// **失败 ⇒ 参照的 `TypeError: keywords must be strings`** ✓（round 50）：先前报
/// `Unsupported`（状态 5，整个文件中止 ✗）—— `f(**{1: 2})` 与
/// `f(**<keys() 含非 str 的映射>)` 都是这条 ✓（`test_extcall` 的 doctest 钉住）。
fn str_text(instance: &Instance, raw: NonNull<Header>, _opcode: u8) -> Result<String, ExecError> {
    if let Some(text) = instance.text_of(raw) {
        return Ok(text.to_owned());
    }
    // **`str` 子类**（round 50）：`text_of` 只认"恰是 `str`" ✗ —— 参照的关键字名**接受子类** ✓
    // （`class S(str)` 作 `**{S("a"): 1}` 的键 ✓）。载荷同构 ⇒ 直接取 WTF-8 文本 ✓。
    if instance.is_str_object(raw) {
        // SAFETY: 刚确认是 `str` 族（载荷同布局）。
        let bytes = unsafe { &*raw.as_ptr().cast::<crate::StrObject>() }.wtf8_bytes();
        return Ok(match core::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => crate::wtf8::to_string_lossy(bytes),
        });
    }
    Err(instance.raise_builtin_error("TypeError", "keywords must be strings"))
}

/// 取函数对象的位置默认值（**借用**，需要时自行 incref）。
/// 函数对象的闭包（**cell 列表**；每项是**借用**的裸引用，不新增引用）。
pub(crate) fn function_closure(instance: &Instance, callable: NonNull<Header>) -> Vec<NonNull<Header>> {
    // SAFETY: 调用方保证 callable 是存活对象；类型身份在调用路径已确认。
    let object = unsafe { &*callable.as_ptr().cast::<FunctionObject>() };
    let _ = instance;
    object.closure()
}

/// **`BC-56`**：把实参绑进局部槽；返回长度 ＝ `co_nlocals` 的槽数组（**新引用**）。
///
/// 顺序与报错类别都按 `BC-56`：仅位置 → 位置或关键字 → `*args` → 仅关键字 → `**kwargs`；
/// 四类错误各成一个 [`ExecError`]（参照实现的**消息**已实测记录在案，等异常对象接线后再原样产出）。
#[allow(clippy::too_many_arguments)]
/// **槽级追踪** ✓（第 653 轮，门控 `PYAWA_SLOT_TRACE="函数名:槽号"`）：把某函数某槽的**每一次读／写**
/// 按**发生顺序**打出来 ✓（句首是动作 ✓）—— 用来夹"先读后写"这类**控制流分岔** ✓
///（`Lib/re._parser._parse` 的槽 14 就是靠它定位 ✓）。不设这个环境变量时**零开销** ✓（只多一次查表 ✓）。
/// **`PYAWA_SLOT_TRACE` 是否启用**（round 250 性能，A2-5）：`execute` 入口查**一次**，
/// 之后 `LOAD_FAST`／`STORE_FAST` 只判一个 `bool` ✓（先前每条指令都要 `OnceLock::get_or_init` ✗）。
fn slot_trace_enabled() -> bool {
    static SLOT_TRACE: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
    SLOT_TRACE
        .get_or_init(|| std::env::var_os("PYAWA_SLOT_TRACE"))
        .is_some()
}

fn slot_trace(instance: &Instance, code: &crate::CodeObject, slot: usize, action: &str) {
    // 只有 `slot_trace_enabled()` 为真才会进来 ✓（环境变量进程内只读一次 ✓）。
    static SLOT_TRACE: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
    let Some(wanted) = SLOT_TRACE
        .get_or_init(|| std::env::var_os("PYAWA_SLOT_TRACE"))
        .as_ref()
    else {
        return;
    };
    let wanted = wanted.to_string_lossy();
    let mut parts = wanted.splitn(2, ':');
    let (Some(name), Some(number)) = (parts.next(), parts.next()) else {
        return;
    };
    if name != code.name() || number.parse::<usize>() != Ok(slot) {
        return;
    }
    eprintln!(
        "[slot] {} name={} 槽={} 站点={} 局部={:?}",
        action,
        code.name(),
        slot,
        instance.current_site(),
        code.varname(slot).unwrap_or("?")
    );
}

pub(crate) fn bind_arguments(
    instance: &Instance,
    code: &CodeObject,
    args: Vec<NonNull<Header>>,
    kwargs: Vec<(NonNull<Header>, NonNull<Header>)>,
    defaults: &[NonNull<Header>],
    kwdefaults: Option<NonNull<Header>>,
    opcode: u8,
    locals: &mut Vec<Option<NonNull<Header>>>,
) -> Result<(), ExecError> {
    locals.clear();
    locals.resize(code.nlocals(), None);
    let argcount = code.argcount();
    let kwonly = code.kwonlyargcount();
    let mut args = args.into_iter();

    // ① 位置实参填进前 `argcount` 个槽
    let mut given = 0usize;
    for slot in 0..argcount {
        match args.next() {
            Some(value) => {
                locals[slot] = Some(value);
                given += 1;
            }
            None => break,
        }
    }

    // ② 多出来的位置实参：收进 `*args`，否则报错
    let extra: Vec<NonNull<Header>> = args.collect();
    // **`*args` 必须无条件绑定** ✓（第 277 轮真 bug ✗）：先前整块写在 `if !extra.is_empty()` **里面** ✗
    // ⇒ **没有多余位置实参时那一格从不绑** ✗ ⇒ 函数体里一读就是"未绑定局部" ✓（CPython 会绑空元组 ✓）。
    // 实测：`def f(a, *p): return len(p)` 调 `f(1)` ⇒ 参照 `0`、本层报未绑定 ✗；
    // `Lib/posixpath.py` 的 `join(a, *p)` 与 `import site` 都撞在它上面 ✓。
    if code.has_varargs() {
        let varargs_slot = argcount + kwonly;
        // **不许 panic** ✓（task-22 第 3 轮加固 ✗）：`nlocals` 若没把 `*args` 槽算进去 ✗
        // （编译器那一半的 bug ✓），先前这里**直接下标** ⇒ Rust panic ✓
        // （实测 `import concurrent.futures.thread` 就是这么炸的 ✓ —— 报错变成**空消息** ✓）。
        // 这里改成**如实报一条 `TypeError`**（带函数名与槽位数 ✓），把 panic 换成能定位的错 ✓。
        if varargs_slot >= locals.len() {
            let release_all = |values: Vec<NonNull<Header>>| {
                for value in values {
                    release(instance, value);
                }
            };
            release_all(extra);
            for slot in locals.iter_mut().filter_map(Option::take) {
                release(instance, slot);
            }
            let message = format!(
                "内部缺陷：{} 的 `*args` 槽 {} 超出 nlocals {}（编译器没把该槽算进 varnames）",
                code.name(),
                varargs_slot,
                locals.len()
            );
            return Err(raise_builtin(instance, "TypeError", &message));
        }
        // **OM-23**：没有多余实参时这个元组是空的 ⇒ 走单例
        locals[varargs_slot] = Some(instance.new_tuple(extra));
    } else if !extra.is_empty() {
        let release_all = |values: Vec<NonNull<Header>>| {
            for value in values {
                release(instance, value);
            }
        };
        let extra_count = extra.len();
        release_all(extra);
        for slot in locals.iter_mut().filter_map(Option::take) {
            release(instance, slot);
        }
        // **多给的位置实参 ＋ 已给的仅关键字实参**（round 63）：参照报文尾巴两者都报 ✓。
        let keyword_only_given = kwargs
            .iter()
            .filter(|(name, _)| {
                match str_text(instance, *name, opcode) {
                    Ok(text) => (0..kwonly)
                        .any(|offset| code.varname(argcount + offset) == Some(text.as_str())),
                    Err(error) => {
                        crate::executor::runtime::discard_error(instance, &error);
                        false
                    }
                }
            })
            .count();
        let message = message_too_many(
            code.qualname(),
            argcount,
            argcount - defaults.len(),
            // **多出来的位置实参有几个就报几个** ✓（round 63 真 bug 修 ✗：先前写死 `given + 1`
            // ⇒ `f(1, 2, 3)` 报 "but 1 was given" ✗；`test_extcall` 实测 ✓）。
            given + extra_count,
            keyword_only_given,
        );
        return Err(raise_builtin(instance, "TypeError", &message));
    }

    // ③ 关键字实参
    // **形参名 ⇒ 槽位的快查表**（round 71，性能）：先前每个关键字实参都线性扫 `varnames` ✗
    // ⇒ `_replace(**{150k 个字段})` 之流是 O(n²) ✗（`test_collections.test_large_size` 的超时源）。
    // 只在大参数量时建表 ✓（普通调用仍走线性小表 ✓）。
    let slot_index: Option<std::collections::HashMap<&str, usize>> =
        if kwargs.len() > 8 || argcount + kwonly > 64 {
            let mut map = std::collections::HashMap::with_capacity(argcount + kwonly);
            for slot in 0..argcount {
                if let Some(name) = code.varname(slot) {
                    map.entry(name).or_insert(slot);
                }
            }
            for offset in 0..kwonly {
                if let Some(name) = code.varname(argcount + offset) {
                    map.entry(name).or_insert(argcount + offset);
                }
            }
            Some(map)
        } else {
            None
        };
    // **位置实参被跳过的起手**：位置匹配要跳过仅位置形参之后的……（原逻辑不变 ✓）
    let mut collected: Vec<(NonNull<Header>, NonNull<Header>)> = Vec::new();
    for (name, value) in kwargs {
        let text = match str_text(instance, name, opcode) {
            Ok(text) => text,
            Err(error) => {
                release(instance, name);
                release(instance, value);
                for slot in locals.iter_mut().filter_map(Option::take) {
                    release(instance, slot);
                }
                return Err(error);
            }
        };

        let (positional_hit, keyword_hit) = match slot_index.as_ref() {
            Some(index) => match index.get(text.as_str()) {
                Some(slot) if *slot < argcount => (Some(*slot), None),
                Some(slot) => (None, Some(*slot)),
                None => (None, None),
            },
            None => (
                (0..argcount).find(|slot| code.varname(*slot) == Some(text.as_str())),
                (0..kwonly)
                    .find(|offset| code.varname(argcount + offset) == Some(text.as_str()))
                    .map(|offset| argcount + offset),
            ),
        };

        let outcome = if let Some(slot) = positional_hit {
            if slot < code.posonlyargcount() {
                // **仅位置形参不能用关键字传；但函数有 `**kwargs` ⇒ 归到 kwargs**（round 213 真 bug 修 ✗）：
                // 参照口径 `def f(self, /, **kw): f(self=1)` ⇒ `kw['self']==1` ✓（不是 TypeError ✓）。
                // 先前一律报错 ✗ ⇒ `Counter(self=42)` 报
                // `__init__() got some positional-only arguments passed as keyword arguments: 'self'` ✗
                //（`test_collections.TestCounter.test_init` ✓）。
                if code.has_varkeywords() {
                    collected.push((name, value));
                    Ok(())
                } else {
                    release(instance, value);
                    release(instance, name);
                    Err(raise_builtin(
                        instance,
                        "TypeError",
                        &message_positional_only(code.name(), std::slice::from_ref(&text)),
                    ))
                }
            } else if locals[slot].is_some() {
                release(instance, value);
                release(instance, name);
                Err(raise_builtin(
                    instance,
                    "TypeError",
                    &message_duplicate(code.qualname(), &text),
                ))
            } else {
                locals[slot] = Some(value);
                release(instance, name);
                Ok(())
            }
        } else if let Some(slot) = keyword_hit {
            if locals[slot].is_some() {
                release(instance, value);
                release(instance, name);
                Err(raise_builtin(
                    instance,
                    "TypeError",
                    &message_duplicate(code.qualname(), &text),
                ))
            } else {
                locals[slot] = Some(value);
                release(instance, name);
                Ok(())
            }
        } else if code.has_varkeywords() {
            collected.push((name, value));
            Ok(())
        } else {
            release(instance, value);
            release(instance, name);
            Err(raise_builtin(
                instance,
                "TypeError",
                &message_unexpected_keyword(code.qualname(), &text),
            ))
        };

        if let Err(error) = outcome {
            for (key, item) in collected {
                release(instance, key);
                release(instance, item);
            }
            for slot in locals.iter_mut().filter_map(Option::take) {
                release(instance, slot);
            }
            return Err(error);
        }
    }

    // ④ 位置形参的默认值（对齐到**尾部**若干位置参数）；缺的一并报出来（参照实现如此）
    let mut missing_positional: Vec<String> = Vec::new();
    for slot in 0..argcount {
        if locals[slot].is_some() {
            continue;
        }
        let from_end = argcount - slot;
        if from_end <= defaults.len() {
            let value = defaults[defaults.len() - from_end];
            // SAFETY: 默认值由函数对象持有，存活。
            unsafe { instance.incref_object(value.as_ptr()) };
            locals[slot] = Some(value);
        } else {
            missing_positional.push(code.varname(slot).unwrap_or("<unknown>").to_owned());
        }
    }
    if !missing_positional.is_empty() {
        for (key, item) in collected {
            release(instance, key);
            release(instance, item);
        }
        for slot in locals.iter_mut().filter_map(Option::take) {
            release(instance, slot);
        }
        let message = message_missing(code.qualname(), &missing_positional, false);
        return Err(raise_builtin(instance, "TypeError", &message));
    }

    // ⑤ 仅关键字形参：先看默认值，缺了一并报出来
    let mut missing_keyword_only: Vec<String> = Vec::new();
    for offset in 0..kwonly {
        let slot = argcount + offset;
        if locals[slot].is_some() {
            continue;
        }
        let name = code.varname(slot).unwrap_or("<unknown>").to_owned();
        let mut found = None;
        if let Some(mapping) = kwdefaults {
            // SAFETY: mapping 由函数对象持有。
            let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
            let name_object = instance.alloc(StrObject::new(instance.singletons().str_type(), name.clone()));
            let name_raw = name_object.as_ptr().cast::<Header>();
            let position = dict
                .find_live_position_checked(|existing| values_equal(instance, existing, name_raw))?;
            if let Some(position) = position {
                found = dict.entry(position).map(|(_, value)| value);
            }
        }
        match found {
            Some(value) => {
                // SAFETY: 默认值由 kwdefaults 持有。
                unsafe { instance.incref_object(value.as_ptr()) };
                locals[slot] = Some(value);
            }
            None => missing_keyword_only.push(name),
        }
    }
    if !missing_keyword_only.is_empty() {
        for (key, item) in collected {
            release(instance, key);
            release(instance, item);
        }
        for slot in locals.iter_mut().filter_map(Option::take) {
            release(instance, slot);
        }
        let message = message_missing(code.qualname(), &missing_keyword_only, true);
        return Err(raise_builtin(instance, "TypeError", &message));
    }

    // ⑥ `**kwargs`
    if code.has_varkeywords() {
        let slot = argcount + kwonly + usize::from(code.has_varargs());
        // **不许 panic** ✓（与上面 `*args` 那条同款加固 ✓）：槽位越界 ⇒ 如实报一条 `TypeError` ✓。
        if slot >= locals.len() {
            for (key, item) in collected {
                release(instance, key);
                release(instance, item);
            }
            for value in locals.iter_mut().filter_map(Option::take) {
                release(instance, value);
            }
            let message = format!(
                "内部缺陷：{} 的 `**kwargs` 槽 {} 超出 nlocals {}（varnames={:?}）",
                code.name(),
                slot,
                locals.len(),
                code.varnames
            );
            return Err(raise_builtin(instance, "TypeError", &message));
        }
        let dict = instance.alloc(DictObject::new(
            instance.hot_type(HotId::Dict).expect("dict 已登记"),
            RefCell::new(collected),
        ));
        locals[slot] = Some(dict.into_raw().cast::<Header>());
    } else if !collected.is_empty() {
        for (key, item) in collected {
            release(instance, key);
            release(instance, item);
        }
    }

    Ok(())
}

/// 为 code object 现取一个 [`Owned`] 守卫（**新增一份引用**）。
pub(crate) fn own_code<'a>(instance: &'a Instance, header: NonNull<Header>) -> Owned<'a, CodeObject> {
    // SAFETY: header 指向本实例的存活 code object；这里新增一份引用交给守卫。
    unsafe { instance.incref_object(header.as_ptr()) };
    Owned::new(header.cast::<CodeObject>(), instance)
}

/// `BC-56` 与调用（`CALL`／`CALL_KW`）。

/// **异常派发**（`BC-60` ①）：按异常表找到处理块，回退值栈到 `depth`、按 `lasti` 压偏移、
/// 压异常实例、跳到入口；没有处理块就把它继续往外抛。
///
/// 两条路径共用它：指令自己报错（`Err(Raised)`）与**恢复时要先抛**（生成器的 `throw`／`close`）。
fn dispatch_raise(
    instance: &Instance,
    frame: &Frame,
    exceptiontable: &[u8],
    offset_bytes: usize,
    exception: crate::raise_guard::RaiseRef,
    decoder: &mut Decoder,
) -> Result<(), ExecError> {
    let table = parse_exception_table(exceptiontable).map_err(ExecError::Decode)?;
    let handler = table
        .iter()
        .find(|entry| entry.start <= offset_bytes && offset_bytes < entry.end);
    let Some(entry) = handler else {
        // 没有处理块 ⇒ 把守卫**原样 move** 给调用方（继续往外抛）。
        return Err(ExecError::Raised { exception });
    };
    if crate::diag::flag_site!("PYAWA_TRY_DEPTH_DEBUG") {
        eprintln!("[try_depth] 展开 实际栈深={} 记账 depth={}", frame.depth(), entry.depth);
    }
    while frame.depth() > entry.depth {
        release(instance, frame.pop(instance)?);
    }
    // **先把值栈弹到异常表记的深度** ✓（第 164 轮的真 bug ✗）：先前漏了这一步 ⇒ 处理块带着多余的
    //   栈项开跑 ✓ ⇒ 症状有两种：「弹出个 `int`」（陈旧的栈项被当成异常 ✓）与 `StackUnderflow` ✗。
    for value in frame.truncate_stack(instance, entry.depth as usize) {
        release(instance, value);
    }
    if entry.lasti {
        push_int(instance, frame, (offset_bytes / 2) as i64)?;
    }
    // `push` 是**借用**接口（内部 `own` 新增一份）⇒ 守卫自己的那份要归还。
    // **RAII**：`discard`（幂等）＝ 旧"`record_consumed` ＋ `release`"；这就是"被处理块接住"
    // 的标准消费点，随后的 Drop 不再重复。
    push(instance, frame, exception.get())?;
    // 只还 `Err` 那份，**保留 `pending` 槽**（旧 `dispatch_raise` 口径：槽是实例可见状态）。
    exception.release_keeping_pending();
    decoder.set_position(entry.target / 2);
    Ok(())
}

/// **恢复一个生成器**：把 `sent` 送进挂起的帧，跑到下一次让出或跑完。
///
/// `SEND` 与生成器方法 `send`／`__next__` 共用这一段——栈效应与"跑完"的记账只有一处真相。
/// 返回的两个值都是**新引用**（调用方接手）。
pub(crate) enum GeneratorOutcome {
    /// 又让出了一次（值是**新引用**）。
    Yielded(NonNull<Header>),
    /// 跑完了（返回值是**新引用**；生成器已置"跑完"）。
    Returned(NonNull<Header>),
}

pub(crate) fn resume_generator(
    instance: &Instance,
    generator: NonNull<Header>,
    sent: Option<NonNull<Header>>,
) -> Result<GeneratorOutcome, ExecError> {
    // SAFETY: 调用方保证 generator 是本实例里存活的生成器。
    let object = unsafe { &*generator.as_ptr().cast::<GeneratorObject>() };
    // **重入守卫** ✓（round 56）：生成器体里再驱动自己 ⇒ 参照 `ValueError: <种类> already executing`；
    // 先前不查 ✗ ⇒ 递归恢复同一帧 ⇒ `帧操作失败：StackUnderflow`（`test_genexps` ✓）。
    if object.running() {
        let word = instance.type_name(unsafe { generator.as_ref() }.ty());
        return Err(crate::executor::runtime::raise_builtin(
            instance,
            "ValueError",
            &format!("{word} already executing"),
        ));
    }
    object.set_running(true);
    let outcome = (|| -> Result<GeneratorOutcome, ExecError> {
    let frame_header = object.frame();
    let generator_frame = Owned::new(
        // SAFETY: frame_header 由生成器持有，这里新增一份引用交给守卫。
        {
            unsafe { instance.incref_object(frame_header.as_ptr()) };
            frame_header.cast::<Frame>()
        },
        instance,
    );
    if generator_frame.get().is_suspended() {
        generator_frame.get().resume()?;
    }
    // "送进去的值"要落在恢复后的值栈顶（`yield` 表达式的值）；`push` 会新增一份引用，
    // 所以送出的那份随后要还（调用方给的是借用的视图或已有引用）。
    match sent {
        Some(value) => {
            push(instance, generator_frame.get(), value)?;
        }
        None => {
            let none = instance.singletons().none();
            push(instance, generator_frame.get(), none)?;
        }
    }
    match execute(instance, &generator_frame) {
        Ok(ExecOutcome::Yielded(value)) => Ok(GeneratorOutcome::Yielded(value)),
        Ok(ExecOutcome::Returned(value)) => {
            object.mark_finished();
            let raw = value_into_raw(instance, value);
            // **异步生成器**跑完不是"返回值"，而是 `StopAsyncIteration`（`async for` 靠它收尾）
            if instance.type_name(unsafe { generator.as_ref() }.ty()) == "async_generator" {
                release(instance, raw);
                return Err(async_generator_exhausted(instance));
            }
            Ok(GeneratorOutcome::Returned(raw))
        }
        Err(error) => {
            // 让出点之后出错 ⇒ 生成器就此作废（参照实现同：之后再取就是耗尽）
            object.mark_finished();
            // **协程**里逃出来的 `StopIteration` 要变成 `RuntimeError`。实测两句话都在，
            // 词由**被驱动的对象种类**决定：协程 ⇒ `coroutine raised StopIteration`，
            // `CO_ITERABLE_COROUTINE`（0x100）生成器 ⇒ `generator raised StopIteration`。
            // 转换放在这里而不是只靠 `INTRINSIC_STOPITERATION_ERROR`，是因为**这里知道种类**
            // （那条 intrinsic 在栈上只看到异常对象）。普通生成器的 `yield from` 不走这条：
            // 那里 `StopIteration` 是**返回值**机制。
            if let ExecError::Raised { exception } = &error {
                // SAFETY: exception 是存活对象。
                let ty = unsafe { exception.get().as_ref() }.ty();
                let stop_iteration = instance.hot_type(HotId::StopIteration).expect("StopIteration 已登记");
                // SAFETY: generator 是本实例里存活的对象。
                let is_coroutine =
                    unsafe { generator.as_ref() }.ty() == instance.hot_type(HotId::Coroutine).expect("coroutine 已登记");
                let code_flags = {
                    let frame_header = object.frame();
                    // SAFETY: 帧由生成器持有，存活。
                    let generator_frame = unsafe { &*frame_header.as_ptr().cast::<Frame>() };
                    match generator_frame.code() {
                        // SAFETY: code 由帧持有，存活。
                        Some(code) => unsafe { code.cast::<CodeObject>().as_ref() }.flags(),
                        None => 0,
                    }
                };
                let iterable_coroutine = code_flags & 0x100 != 0;
                // **异步生成器**（round 245）：体里逃出来的 `StopIteration`／`StopAsyncIteration`
                // 都要变成 `RuntimeError`（参照原话 `async generator raised …` ✓；
                // `Lib/test/test_asyncgen.py` 的 exception_05／06 ✓）。
                // SAFETY: generator 存活。
                let is_async_generator =
                    unsafe { generator.as_ref() }.ty() == instance.hot_type(HotId::AsyncGenerator).expect("async_generator 已登记");
                if is_async_generator {
                    let stop_async_iteration = instance.hot_type(HotId::StopAsyncIteration).expect("StopAsyncIteration 已登记");
                    let word = if instance.is_subtype(ty, stop_iteration) {
                        Some("StopIteration")
                    } else if instance.is_subtype(ty, stop_async_iteration) {
                        Some("StopAsyncIteration")
                    } else {
                        None
                    };
                    if let Some(word) = word {
                        let message = format!("async generator raised {word}");
                        let wrapper = crate::builtin_objects::exception_instance(
                            instance,
                            "RuntimeError",
                            vec![instance.new_str(&message)],
                        );
                        unsafe {
                            instance.incref_object(exception.get().as_ptr());
                            instance.incref_object(exception.get().as_ptr());
                        }
                        let _ = crate::builtin_objects::ExceptionObject::set_cause_context_suppress(
                            instance,
                            wrapper,
                            Some(exception.get()),
                            Some(exception.get()),
                            true,
                        );
                        // **RAII**：原异常那份由 `error` 守卫在返回时 Drop 归还（cause/context 各持
                        // 一份 ⇒ 手工 incref 两次后不再显式 release）。
                        return Err(ExecError::Raised {
                            exception: crate::raise_guard::RaiseRef::from_owned(instance, wrapper),
                        });
                    }
                }
                if instance.is_subtype(ty, stop_iteration) && (is_coroutine || iterable_coroutine) {
                    let word = if is_coroutine { "coroutine" } else { "generator" };
                    let message = format!("{word} raised StopIteration");
                    // **PEP 479**：包装出的 `RuntimeError` 要带走 cause／context（round 64 ✓）。
                    let wrapper = crate::builtin_objects::exception_instance(
                        instance,
                        "RuntimeError",
                        vec![instance.new_str(&message)],
                    );
                    // 原异常要给**两份**引用（cause 与 context 各一份 ✓）+ 错误自己那份
                    // = **3 份** ⇒ 先各加一份（两次 ✓），下面再还错误自己那份 ✓。
                    unsafe {
                        instance.incref_object(exception.get().as_ptr());
                        instance.incref_object(exception.get().as_ptr());
                    }
                    let _ = crate::builtin_objects::ExceptionObject::set_cause_context_suppress(
                        instance,
                        wrapper,
                        Some(exception.get()),
                        Some(exception.get()),
                        true,
                    );
                    // **RAII**：原异常那份由 `error` 守卫在返回时 Drop 归还（cause/context 各持
                    // 一份 ⇒ 手工 incref 两次后不再显式 release）。
                    return Err(ExecError::Raised {
                        exception: crate::raise_guard::RaiseRef::from_owned(instance, wrapper),
                    });
                }
            }
            Err(error)
        }
    }
    })();
    object.set_running(false);
    outcome
}

/// 异步生成器耗尽时抛的东西（`async for` 的结束信号）。
pub(crate) fn async_generator_exhausted(instance: &Instance) -> ExecError {
    let exception = crate::builtin_objects::exception_instance(
        instance,
        "StopAsyncIteration",
        Vec::new(),
    );
    raise(instance, exception)
}

/// **恢复生成器并立刻抛一个异常**（`throw`／`close`）：异常放进帧的"待抛"格，
/// 由 `execute` 按**本帧的**异常表派发（生成器体里的 `try/except` 因此能接住）。
pub(crate) fn resume_generator_with_raise(
    instance: &Instance,
    generator: NonNull<Header>,
    exception: NonNull<Header>,
) -> Result<GeneratorOutcome, ExecError> {
    // SAFETY: 调用方保证 generator 是本实例里存活的生成器。
    let object = unsafe { &*generator.as_ptr().cast::<GeneratorObject>() };
    // **A-2b**：与 [`resume_generator`] 对称地记账 `running` —— throw／close 也是在**执行**
    // 生成器体（先前不置位 ⇒ 执行期间对自身的 throw／close 检测不到、A-2a 的委托帧也会把它
    // 当"未在执行"）。
    object.set_running(true);
    let outcome = (|| -> Result<GeneratorOutcome, ExecError> {
        let frame_header = object.frame();
        let generator_frame = Owned::new(
            // SAFETY: frame_header 由生成器持有，这里新增一份引用交给守卫。
            {
                unsafe { instance.incref_object(frame_header.as_ptr()) };
                frame_header.cast::<Frame>()
            },
            instance,
        );
        if generator_frame.get().is_suspended() {
            generator_frame.get().resume()?;
        }
        // 帧接手的是**新引用**（`Frame::clear` 会释放它）
        // SAFETY: exception 由调用方保证存活。
        unsafe { instance.incref_object(exception.as_ptr()) };
        if let Some(previous) = generator_frame.get().set_pending_raise(Some(exception)) {
            // SAFETY: 被顶下来的那份由帧交出。
            unsafe { instance.release_object(previous.as_ptr()) };
        }
        match execute(instance, &generator_frame) {
            Ok(ExecOutcome::Yielded(value)) => Ok(GeneratorOutcome::Yielded(value)),
            Ok(ExecOutcome::Returned(value)) => {
                object.mark_finished();
                Ok(GeneratorOutcome::Returned(value_into_raw(instance, value)))
            }
            Err(error) => {
                object.mark_finished();
                Err(error)
            }
        }
    })();
    object.set_running(false);
    outcome
}

/// **A-2b**：`yield from` 委托链（**外→内**），链上**每层持一份引用**（`Drop` 全部归还）。
///
/// 先前只存裸指针、靠"每层被上一层帧值栈保活"—— 当前回卷顺序（只向 index-1 走、
/// 经过的层不再解引用）是安全的，但那是**隐式不变量**；这里改成显式持引用，
/// 以后若回卷顺序改动（例如回头读深层生成器）也不会 UAF。900 层也就 900 次 incref。
pub(crate) struct YieldFromChain<'a> {
    instance: &'a Instance,
    items: Vec<NonNull<Header>>,
}

impl<'a> YieldFromChain<'a> {
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    #[inline]
    pub(crate) fn get(&self, index: usize) -> NonNull<Header> {
        self.items[index]
    }

    pub(crate) fn last(&self) -> Option<NonNull<Header>> {
        self.items.last().copied()
    }
}

impl Drop for YieldFromChain<'_> {
    fn drop(&mut self) {
        for item in &self.items {
            // SAFETY: 每个条目都是本链新增的一份引用，这里归还。
            unsafe { self.instance.release_object(item.as_ptr()) };
        }
    }
}

/// **A-2b**：沿 `yield from` 委托链收集生成器（**外→内**；显式循环）。
///
/// `_PyGen_yf` 等价：生成器挂起于 `yield from` 时，被委托对象就是挂起点值栈 TOS
/// （`YIELD_VALUE` 已把让出值弹掉、`SEND` 把接收者留在下面）。只沿**生成器**走；
/// 普通子迭代器（`yield from [1, 2]`）到此为止 —— 其 throw/close 语义保持基线
/// （参照里对没有 `throw`／`close` 的子迭代器也是"把异常抛回本层"）。
///
/// 链长受 `recursion_limit` 约束（超限报可捕获 `RecursionError`）；本函数**不递归**。
pub(crate) fn yield_from_chain<'a>(
    instance: &'a Instance,
    generator: NonNull<Header>,
) -> Result<YieldFromChain<'a>, ExecError> {
    let limit = instance.recursion_limit();
    let generator_type = instance.hot_type(HotId::Generator);
    let mut items: Vec<NonNull<Header>> = Vec::new();
    let mut current = generator;
    loop {
        // SAFETY: current 存活（外层由调用方／上一层帧值栈保活），本链新增一份引用。
        unsafe { instance.incref_object(current.as_ptr()) };
        items.push(current);
        if items.len() > limit {
            // 未构造完成也要归还本链已加的引用。
            for item in &items {
                // SAFETY: 上面逐条新增。
                unsafe { instance.release_object(item.as_ptr()) };
            }
            return Err(instance
                .raise_builtin_error("RecursionError", "maximum recursion depth exceeded"));
        }
        // SAFETY: current 是生成器（调用方／下面的 subtype 检查保证），存活。
        let object = unsafe { &*current.as_ptr().cast::<GeneratorObject>() };
        // SAFETY: 帧由生成器持有，存活。
        let frame = unsafe { &*object.frame().as_ptr().cast::<Frame>() };
        // **只在挂起态**沿链走：执行中的帧 `suspended_yield_from` 可能是上次挂起的残值
        //（`Frame::resume` 现在会清它，这里再挡一道）；挂起时值栈在恢复点里，读恢复点栈顶。
        if !frame.is_suspended() || !frame.suspended_yield_from() {
            break;
        }
        let Some(receiver) = frame.suspended_stack_top(instance) else {
            break;
        };
        // SAFETY: receiver 在帧值栈上，存活。
        let receiver_type = unsafe { receiver.as_ref() }.ty();
        let Some(generator_type) = generator_type else {
            break;
        };
        if !instance.is_subtype(receiver_type, generator_type) {
            break;
        }
        // 已结束／正在执行的被委托生成器不再深入（交给它自己的 resume 语义）。
        // SAFETY: receiver 是生成器（subtype 检查）。
        let receiver_object = unsafe { &*receiver.as_ptr().cast::<GeneratorObject>() };
        if receiver_object.finished() || receiver_object.running() {
            break;
        }
        current = receiver;
    }
    Ok(YieldFromChain { instance, items })
}

/// **A-2b**：内层生成器已"返回"（`StopIteration.value`）⇒ 把父帧从 `yield from` 挂起点
/// 送到 `END_SEND`（值压栈、ip 指向 `SEND` 前向目标）并继续执行父帧。
///
/// `value` 是**新引用**（交给父帧值栈；失败路径归还）。
fn complete_yield_from<'a>(
    instance: &'a Instance,
    generator: NonNull<Header>,
    value: NonNull<Header>,
) -> Result<GeneratorOutcome, ExecError> {
    // SAFETY: generator 是链上存活的生成器。
    let object = unsafe { &*generator.as_ptr().cast::<GeneratorObject>() };
    let frame_header = object.frame();
    // SAFETY: 帧由生成器持有，存活；目标在挂起时由 `SEND` 记录。
    let target = unsafe { &*frame_header.as_ptr().cast::<Frame>() }.yield_from_return_target();
    let generator_frame = Owned::new(
        // SAFETY: 新增一份引用交给守卫。
        {
            unsafe { instance.incref_object(frame_header.as_ptr()) };
            frame_header.cast::<Frame>()
        },
        instance,
    );
    if generator_frame.get().is_suspended() {
        if let Err(error) = generator_frame.get().resume() {
            // SAFETY: 还没交给帧，value 仍归本函数。
            unsafe { instance.release_object(value.as_ptr()) };
            return Err(error.into());
        }
    }
    // **A-2b**：这里也在执行生成器体（把父帧送到 `END_SEND`）⇒ 与 `resume_generator` 一样
    // 记账 `running`（若父帧的代码里再操作自身，能按参照报 `ValueError: … already executing`）。
    object.set_running(true);
    generator_frame.get().set_instruction_pointer(target);
    // 值栈此时是 `[接收者]`；压上返回值后从 `END_SEND` 继续（它会把接收者收掉）。
    if let Err(error) = generator_frame.get().push(value) {
        // SAFETY: push 失败没接手 value。
        unsafe { instance.release_object(value.as_ptr()) };
        // 失败路径也要清 `running`（否则生成器永久 already executing）。
        object.set_running(false);
        return Err(error.into());
    }
    let outcome = match execute(instance, &generator_frame) {
        Ok(ExecOutcome::Yielded(value)) => Ok(GeneratorOutcome::Yielded(value)),
        Ok(ExecOutcome::Returned(value)) => {
            object.mark_finished();
            Ok(GeneratorOutcome::Returned(value_into_raw(instance, value)))
        }
        Err(error) => {
            object.mark_finished();
            Err(error)
        }
    };
    object.set_running(false);
    outcome
}

/// **A-2b**：`gen.throw(exc)` 的 PEP 380 链路由 —— 异常沿委托链送到**最内层**生成器的
/// 挂起点，再按"内层让出／返回／抛异常"逐层回卷（显式循环，不吃原生栈）。
pub(crate) fn generator_throw_through_yield_from<'a>(
    instance: &'a Instance,
    chain: &YieldFromChain<'a>,
    generator: NonNull<Header>,
    exception: NonNull<Header>,
) -> Result<GeneratorOutcome, ExecError> {
    if chain.len() == 1 {
        return resume_generator_with_raise(instance, generator, exception);
    }
    // **`close_on_genexit`**：`throw(GeneratorExit)` 先把子链关掉（参照 `gen_close_iter`），
    // 再把 `GeneratorExit` 抛进本层生成器。
    // SAFETY: exception 由调用方保证存活。
    let exception_type = unsafe { exception.as_ref() }.ty();
    let generator_exit = instance
        .hot_type(HotId::GeneratorExit)
        .expect("GeneratorExit 已登记");
    if instance.is_subtype(exception_type, generator_exit) {
        // 子链（被委托那一段）单独建一份链（RAII 持有引用），按 `gen_close_iter` 关掉。
        let sub = yield_from_chain(instance, chain.get(1))?;
        match generator_close_through_yield_from(instance, &sub) {
            Ok(outcome) => {
                // 子链正常关掉 ⇒ 照 `gen_close_iter` 把 `GeneratorExit` 抛进本层。
                // `close` 的返回值（内层 return 值）对 `throw(GeneratorExit)` 无意义 ⇒ 归还。
                if let GeneratorOutcome::Returned(value) = outcome {
                    // SAFETY: value 是 close 路由交出的新引用。
                    unsafe { instance.release_object(value.as_ptr()) };
                }
                return resume_generator_with_raise(instance, generator, exception);
            }
            Err(ExecError::Raised { exception: raised }) => {
                // 子链关闭途中抛出其它异常 ⇒ 抛进本层挂起点（本层的 except 可接住）。
                let pointer = raised.get();
                let outcome = resume_generator_with_raise(instance, generator, pointer);
                raised.discard();
                return outcome;
            }
            Err(other) => return Err(other),
        }
    }
    let mut outcome =
        resume_generator_with_raise(instance, chain.last().expect("链非空"), exception);
    for index in (0..chain.len() - 1).rev() {
        let parent = chain.get(index);
        outcome = match outcome {
            Ok(GeneratorOutcome::Yielded(value)) => {
                // 内层让出的值就是本次 `throw` 的返回值（外层各层保持挂起）。
                return Ok(GeneratorOutcome::Yielded(value));
            }
            Ok(GeneratorOutcome::Returned(value)) => {
                complete_yield_from(instance, parent, value)
            }
            Err(ExecError::Raised { exception: raised }) => {
                // SAFETY: raised 持有存活异常对象。
                let raised_type = unsafe { raised.get().as_ref() }.ty();
                let stop_iteration = instance
                    .hot_type(HotId::StopIteration)
                    .expect("StopIteration 已登记");
                if instance.is_subtype(raised_type, stop_iteration) {
                    // 内层逃出的 `StopIteration` ⇒ 外层 `yield from` 以它的 `value` 完成。
                    // SAFETY: 类型已确认。
                    let value = unsafe {
                        &*raised.get().as_ptr().cast::<ExceptionObject>()
                    }
                    .args()
                    .first()
                    .copied();
                    let value = match value {
                        Some(value) => {
                            // SAFETY: 值由异常对象持有，新增一份交给父帧。
                            unsafe { instance.incref_object(value.as_ptr()) };
                            value
                        }
                        None => instance.new_none(),
                    };
                    raised.discard();
                    complete_yield_from(instance, parent, value)
                } else {
                    // 其余异常：在父帧挂起点重抛（父帧的 try/except 能接住）。
                    let pointer = raised.get();
                    let result = resume_generator_with_raise(instance, parent, pointer);
                    raised.discard();
                    result
                }
            }
            Err(other) => return Err(other),
        };
    }
    outcome
}

/// **A-2b**：`gen.close()` 的 PEP 380 链路由 —— 从**最内层**开始逐层收 `GeneratorExit`
/// （显式循环、不吃原生栈；顺序＝最内层 `finally` 先、再逐层向外）。
///
/// 返回 `GeneratorOutcome::Returned(value)` 表示 `close()` 的返回值（最外层关掉时的返回值）；
/// "关闭中又让出" 照参照报 `RuntimeError: generator ignored GeneratorExit`。
pub(crate) fn generator_close_through_yield_from<'a>(
    instance: &'a Instance,
    chain: &YieldFromChain<'a>,
) -> Result<GeneratorOutcome, ExecError> {
    if chain.len() == 1 {
        // 防御性：单层不应走这里；按"抛 GeneratorExit"一层的语义处理。
        return close_one_generator(instance, chain.get(0));
    }
    let generator_exit = instance
        .hot_type(HotId::GeneratorExit)
        .expect("GeneratorExit 已登记");
    // 一份 `GeneratorExit` 新引用，循环里每次借给 `resume_generator_with_raise`。
    let exit = crate::raise_guard::PendingRef::from_owned(
        instance,
        crate::builtin_objects::exception_instance(instance, "GeneratorExit", Vec::new()),
    );
    // 待注入外层的异常：`None` ⇒ `GeneratorExit`；`Some` ⇒ 内层关闭途中抛出的其它异常。
    let mut pending: Option<crate::raise_guard::RaiseRef> = None;
    let mut result: Option<NonNull<Header>> = None;
    for index in (0..chain.len()).rev() {
        let level = chain.get(index);
        let outermost = index == 0;
        let pointer = match &pending {
            Some(raised) => raised.get(),
            None => exit.get().expect("GeneratorExit 存活"),
        };
        let outcome = resume_generator_with_raise(instance, level, pointer);
        // 旧 pending 已借出且不再需要（下面按本轮结果重设）。
        if let Some(previous) = pending.take() {
            previous.discard();
        }
        match outcome {
            Ok(GeneratorOutcome::Yielded(value)) => {
                // 关闭中又让出 ⇒ `RuntimeError: generator ignored GeneratorExit`。
                // SAFETY: value 是新引用，用不上了。
                unsafe { instance.release_object(value.as_ptr()) };
                let error = ExecError::Raised {
                    exception: crate::raise_guard::RaiseRef::from_owned(
                        instance,
                        crate::builtin_objects::exception_instance(
                            instance,
                            "RuntimeError",
                            vec![instance.new_str("generator ignored GeneratorExit")],
                        ),
                    ),
                };
                if outermost {
                    return Err(error);
                }
                if let ExecError::Raised { exception } = error {
                    pending = Some(exception);
                }
            }
            Ok(GeneratorOutcome::Returned(value)) => {
                if outermost {
                    result = Some(value);
                } else {
                    // SAFETY: 内层的关闭返回值对整条链无意义（参照同样丢弃）。
                    unsafe { instance.release_object(value.as_ptr()) };
                }
            }
            Err(ExecError::Raised { exception: raised }) => {
                // SAFETY: raised 持有存活异常对象。
                let raised_type = unsafe { raised.get().as_ref() }.ty();
                if instance.is_subtype(raised_type, generator_exit) {
                    // 正常关闭：继续向外抛 `GeneratorExit`。
                    raised.discard();
                } else if instance.type_name(raised_type) == "StopIteration" {
                    // 参照口径：`StopIteration` ⇒ 取它的值当 close 的返回值。
                    // SAFETY: 类型身份已确认。
                    let value = unsafe {
                        &*raised.get().as_ptr().cast::<ExceptionObject>()
                    }
                    .args()
                    .first()
                    .copied();
                    let value = match value {
                        Some(value) => {
                            // SAFETY: 值由异常对象持有，新增一份。
                            unsafe { instance.incref_object(value.as_ptr()) };
                            value
                        }
                        None => instance.new_none(),
                    };
                    raised.discard();
                    if outermost {
                        result = Some(value);
                    } else {
                        // SAFETY: 内层返回值丢弃。
                        unsafe { instance.release_object(value.as_ptr()) };
                    }
                } else if outermost {
                    return Err(ExecError::Raised { exception: raised });
                } else {
                    // 关闭途中的其它异常 ⇒ 抛进外层挂起点（外层 try/except 能接住）。
                    pending = Some(raised);
                }
            }
            Err(other) => return Err(other),
        }
    }
    let value = result.unwrap_or_else(|| instance.new_none());
    Ok(GeneratorOutcome::Returned(value))
}

/// 单层 `close()` 的兜底路径（链路由的防御分支；语义同 `generator_close_native`）。
fn close_one_generator(
    instance: &Instance,
    generator: NonNull<Header>,
) -> Result<GeneratorOutcome, ExecError> {
    let exit = crate::raise_guard::PendingRef::from_owned(
        instance,
        crate::builtin_objects::exception_instance(instance, "GeneratorExit", Vec::new()),
    );
    match resume_generator_with_raise(instance, generator, exit.get().expect("GeneratorExit 存活")) {
        Ok(GeneratorOutcome::Yielded(value)) => {
            // SAFETY: value 是新引用。
            unsafe { instance.release_object(value.as_ptr()) };
            Err(crate::executor::runtime::raise_builtin(
                instance,
                "RuntimeError",
                "generator ignored GeneratorExit",
            ))
        }
        Ok(outcome) => Ok(outcome),
        Err(ExecError::Raised { exception }) => {
            // SAFETY: exception 是存活对象。
            let ty = unsafe { exception.get().as_ref() }.ty();
            let generator_exit = instance
                .hot_type(HotId::GeneratorExit)
                .expect("GeneratorExit 已登记");
            if instance.is_subtype(ty, generator_exit) {
                exception.discard();
                Ok(GeneratorOutcome::Returned(instance.new_none()))
            } else {
                Err(ExecError::Raised { exception })
            }
        }
        Err(other) => Err(other),
    }
}

/// 跑一段 code object，直到 `RETURN_VALUE`。
///
/// **BC-42**：指令指针沿途写回帧（码元单位），因此挂起／恢复有据可依。
/// **当前全局映射的 RAII 守卫**（第 156 轮）：`Drop` 时恢复上一格 ✓ ⇒ `execute` 里**任何**提前返回
/// （含 `?`）都安全 ✓（生成器挂起返回时也算「本帧不活跃」✓，恢复正是对的 ✓）。
/// **当前帧的 RAII 守卫** ✓（第 230 轮）：与全局映射那只**同款** ✓ —— 进帧时公布、出帧时还原 ✓。
/// **异常状态的 RAII 守卫**（round 62）：进入 `execute` 记下当前深度，退出时截断回去 ✓。
///
/// `Drop` 覆盖**所有**退出路径（正常返回、异常逃逸、生成器挂起、以及 `?` 提前返回 ✓）。
struct ExceptionStateGuard<'a> {
    instance: &'a Instance,
    depth: usize,
}

impl<'a> ExceptionStateGuard<'a> {
    fn install(instance: &'a Instance) -> Self {
        Self {
            instance,
            depth: instance.exception_depth(),
        }
    }
}

impl Drop for ExceptionStateGuard<'_> {
    fn drop(&mut self) {
        self.instance.truncate_exception_state(self.depth);
    }
}

struct CurrentFrameGuard<'a> {
    instance: &'a Instance,
    previous: Option<NonNull<Header>>,
}

impl<'a> CurrentFrameGuard<'a> {
    fn install(instance: &'a Instance, frame: Option<NonNull<Header>>) -> Self {
        // **调用栈**（第 617 轮 ✓）：`sys._getframemodulename(1)` 要回到调用者那一帧 ✓。
        if let Some(entered) = frame {
            // **`f_back` 链**（task-43）：入帧时把**当前（调用者）帧**接上 ✓ ——
            // `entered` 帧接手一份**新引用** ✓ ⇒ 调用者返回后捕获的帧仍能读 `f_back` ✓
            //（参照同款；帧链无环 ⇒ 不会成环 ✓）。生成器恢复时按"本次恢复者"重接 ✓。
            if let Some(caller) = instance.current_frame() {
                if caller != entered {
                    // SAFETY: caller 是当前执行的帧，存活；`entered` 是即将执行的帧，存活。
                    let entered_ref = unsafe { &*entered.as_ptr().cast::<crate::frame::Frame>() };
                    // SAFETY: 同上 —— 帧要自己那份引用。
                    unsafe { instance.incref_object(caller.as_ptr()) };
                    if let Some(previous) = entered_ref.set_f_back(Some(caller)) {
                        // SAFETY: 被顶下来的那份由本帧交出。
                        unsafe { instance.release_object(previous.as_ptr()) };
                    }
                }
            }
            crate::builtin_objects::push_frame(entered);
        }
        let previous = instance.set_current_frame(frame);
        Self { instance, previous }
    }
}

impl Drop for CurrentFrameGuard<'_> {
    fn drop(&mut self) {
        if self.instance.current_frame().is_some() {
            crate::builtin_objects::pop_frame();
        }
        self.instance.set_current_frame(self.previous);
    }
}

struct CurrentGlobalsGuard<'a> {
    instance: &'a Instance,
    previous: Option<NonNull<Header>>,
}

impl<'a> CurrentGlobalsGuard<'a> {
    fn install(instance: &'a Instance, globals: Option<NonNull<Header>>) -> Self {
        let previous = instance.set_current_globals(globals);
        Self { instance, previous }
    }
}

impl Drop for CurrentGlobalsGuard<'_> {
    fn drop(&mut self) {
        self.instance.set_current_globals(self.previous);
    }
}

/// B Phase2：全量帧链 vs 轻量（只维护 `current_frame`，省 `f_back`／`push_frame`）。
enum FrameChainGuard<'a> {
    Full(CurrentFrameGuard<'a>),
    Light {
        instance: &'a Instance,
        previous: Option<NonNull<Header>>,
    },
}

impl<'a> FrameChainGuard<'a> {
    /// 装全量帧链（生成器／委托／追踪／首次需要 `f_back` 时）。
    fn full(instance: &'a Instance, frame: Option<NonNull<Header>>) -> Self {
        Self::Full(CurrentFrameGuard::install(instance, frame))
    }

    /// 轻量：仍接 `f_back`（`sys._getframe().f_back` 正确），但跳过 `push_frame` 侧车栈。
    fn light(instance: &'a Instance, frame: Option<NonNull<Header>>) -> Self {
        if let Some(entered) = frame {
            if let Some(caller) = instance.current_frame() {
                if caller != entered {
                    // SAFETY: caller／entered 均为存活帧。
                    let entered_ref = unsafe { &*entered.as_ptr().cast::<crate::frame::Frame>() };
                    unsafe { instance.incref_object(caller.as_ptr()) };
                    if let Some(previous) = entered_ref.set_f_back(Some(caller)) {
                        unsafe { instance.release_object(previous.as_ptr()) };
                    }
                }
            }
        }
        let previous = instance.set_current_frame(frame);
        Self::Light { instance, previous }
    }
}

impl Drop for FrameChainGuard<'_> {
    fn drop(&mut self) {
        match self {
            // `CurrentFrameGuard` 的 Drop 在字段析构时跑。
            Self::Full(_guard) => {}
            Self::Light { instance, previous } => {
                instance.set_current_frame(*previous);
            }
        }
    }
}

/// 读 **cell 槽第 `slot` 格**那个 cell 的值（**新引用**交给调用方）——`LOAD_DEREF` 与本轮新增的
/// `LOAD_FROM_DICT_OR_DEREF` 的兜底路**共用这一处真相**（第 267 轮的诊断在此保留 ✓）。
fn load_deref_value(
    instance: &Instance,
    frame: &Frame,
    code: &CodeObject,
    slot: usize,
) -> Result<NonNull<Header>, ExecError> {
    let cell = match frame.cell(slot) {
        Ok(Some(cell)) => cell,
        Ok(None) => {
            // **诊断升级 ＋ 更接近参照** ✓（第 267 轮）：参照在同样情形给 `NameError` ✓
            // ⇒ 把 **cell 名字**与**作用域**一起报出来 ✓（先前只说"cell 是空的" ✗ ⇒ 无从下手 ✓）。
            let name = localsplus_name(code, slot);
            let message = format!(
                "cannot access free variable '{name}' where it is not associated with a value yet（作用域 {} ✓ 指令 {} ✓）",
                code.name(),
                frame.instruction_pointer()
            );
            return Err(instance.raise_builtin_error("NameError", &message));
        }
        Err(error) => return Err(ExecError::Frame(error)),
    };
    // SAFETY: cell 由帧的 cell 槽持有，存活。
    let object = unsafe { &*cell.as_ptr().cast::<crate::cell::CellObject>() };
    let Some(value) = object.value() else {
        let name = localsplus_name(code, slot);
        let message = format!(
            "cannot access free variable '{name}' where it is not associated with a value yet（作用域 {} ✓ 指令 {} ✓）",
            code.name(),
            frame.instruction_pointer()
        );
        return Err(instance.raise_builtin_error("NameError", &message));
    };
    // SAFETY: 值由 cell 持有，存活。
    unsafe { instance.incref_object(value.as_ptr()) };
    Ok(value)
}

/// **本地追踪的 `'line'` 事件**（round 181）：行号变化时调帧上 `f_trace` 回调
/// （`trace(frame, 'line', None)`；参照的本地追踪只对**设了 `f_trace` 的那一帧**生效 ✓）。
///
/// 递归保护：回调执行期间不再下发事件（`trace_dispatching`），防追踪函数自己被追。
fn trace_line_event<'a>(
    instance: &'a Instance,
    frame: &Owned<'a, Frame>,
    code: &CodeObject,
) -> Result<(), ExecError> {
    let line = line_at_offset(code, frame.get().instruction_pointer()) as i64;
    if line == frame.get().trace_last_line() {
        return Ok(());
    }
    if instance.trace_dispatching() {
        return Ok(());
    }
    // `f_trace` 在**挂载实例字典**里（round 179 的口径 ✓）。
    // SAFETY: frame 由调用方持有，存活。
    // SAFETY: frame 由调用方持有，存活。
    let header = unsafe { frame.as_ptr().cast::<Header>().as_ref() };
    let Some(trace) = header
        .instance_dict()
        .and_then(|dict| instance.dict_get(dict, "f_trace"))
    else {
        return Ok(());
    };
    // **`f_trace_lines=False` 时不发 `'line'` 事件**（round 182）：参照里本地追踪也要过这个开关 ✓。
    if let Some(lines) = header
        .instance_dict()
        .and_then(|dict| instance.dict_get(dict, "f_trace_lines"))
    {
        if instance.truthiness_of(lines).map(|enabled| !enabled).unwrap_or(false) {
            return Ok(());
        }
    }
    // 非可调用值（`test_lineno_with_tracing` 的 `f_trace = True`）⇒ 不发事件 ✓
    // （`trace_active` 只在可调用时置位，这里再守一次，防"设了之后又被换成不可调用值"）。
    if crate::executor::attribute::attribute_lookup_swallowing(instance, trace, "__call__").is_none() {
        return Ok(());
    }
    frame.get().set_trace_last_line(line);
    let frame_value = frame.as_ptr().cast::<Header>();
    let event = instance.new_str("line");
    // 参照的本地追踪回调签名是 `trace(frame, event, arg)` ✓（arg 对 `'line'` 事件是 `None` ✓）。
    let argument = instance.retain(instance.singletons().none());
    instance.set_trace_dispatching(true);
    let result = crate::executor::call::call_callable(
        instance,
        trace,
        None,
        vec![instance.retain(frame_value), event, argument],
        Vec::new(),
        0,
    );
    instance.set_trace_dispatching(false);
    match result {
        Ok(value) => {
            // SAFETY: 返回值是本函数的新引用。
            unsafe { instance.release_object(value.as_ptr()) };
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// 指令**分派组**（round 249 性能，A2-4；`BC-50`：仍**按名字**分派 —— 表用名字建）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum OpGroup {
    Calls,
    Misc,
    Checks,
    Names,
    Locals,
    Operators,
    Jumps,
    Containers,
    Iterators,
    Match,
    Format,
    Exceptions,
    Imports,
    Attributes,
    Generators,
}

/// 分派组表：名字 → `OpGroup`（唯一真相在 `execute` 的旧 `match name` 语义里，逐条照搬 ✓）。
const DISPATCH_GROUPS: &[(OpGroup, &[&str])] = &[
    (
        OpGroup::Calls,
        &[
            "DICT_MERGE",
            "DICT_UPDATE",
            "CALL_FUNCTION_EX",
            "CALL_INTRINSIC_1",
            "CALL_INTRINSIC_2",
            "LOAD_BUILD_CLASS",
            "LOAD_SPECIAL",
            "PUSH_NULL",
            "MAKE_FUNCTION",
            "SET_FUNCTION_ATTRIBUTE",
            "CALL",
            "CALL_KW",
        ],
    ),
    (
        OpGroup::Misc,
        &[
            "RESUME",
            "NOP",
            "POP_TOP",
            "NOT_TAKEN",
            "LOAD_SMALL_INT",
            "CACHE",
        ],
    ),
    (
        OpGroup::Checks,
        &["CHECK_BOUNDARY_IN", "CHECK_BOUNDARY_OUT", "CHECK_ASSIGNMENT"],
    ),
    (
        OpGroup::Names,
        &[
            "LOAD_COMMON_CONSTANT",
            "LOAD_NAME",
            "LOAD_GLOBAL",
            "STORE_GLOBAL",
            "DELETE_GLOBAL",
            "STORE_NAME",
            "DELETE_NAME",
        ],
    ),
    (
        OpGroup::Locals,
        &[
            "COPY_FREE_VARS",
            "MAKE_CELL",
            "LOAD_LOCALS",
            "STORE_DEREF",
            "DELETE_DEREF",
            "LOAD_DEREF",
            "LOAD_FROM_DICT_OR_DEREF",
            "LOAD_FROM_DICT_OR_GLOBALS",
            "LOAD_CONST",
            "LOAD_FAST",
            "LOAD_FAST_CHECK",
            "LOAD_FAST_BORROW",
            "STORE_FAST",
            "DELETE_FAST",
            "LOAD_FAST_AND_CLEAR",
            "STORE_FAST_LOAD_FAST",
            "LOAD_FAST_LOAD_FAST",
            "LOAD_FAST_BORROW_LOAD_FAST_BORROW",
            "STORE_FAST_STORE_FAST",
        ],
    ),
    (
        OpGroup::Operators,
        &[
            "TO_BOOL",
            "UNARY_NOT",
            "UNARY_NEGATIVE",
            "UNARY_INVERT",
            "CONTAINS_OP",
            "IS_OP",
            "COMPARE_OP",
            "BINARY_OP",
        ],
    ),
    (
        OpGroup::Jumps,
        &[
            "JUMP_FORWARD",
            "JUMP_BACKWARD",
            "JUMP_BACKWARD_NO_INTERRUPT",
            "POP_JUMP_IF_TRUE",
            "POP_JUMP_IF_FALSE",
            "POP_JUMP_IF_NONE",
            "POP_JUMP_IF_NOT_NONE",
        ],
    ),
    (
        OpGroup::Containers,
        &[
            "BUILD_TUPLE",
            "BUILD_LIST",
            "BUILD_SET",
            "BUILD_SLICE",
            "BINARY_SLICE",
            "BUILD_MAP",
            "BUILD_STRING",
            "UNPACK_SEQUENCE",
            "UNPACK_EX",
            "LIST_APPEND",
            "SET_ADD",
            "MAP_ADD",
            "LIST_EXTEND",
            "SET_UPDATE",
            "GET_LEN",
            "STORE_SUBSCR",
            "STORE_SLICE",
            "DELETE_SUBSCR",
        ],
    ),
    (
        OpGroup::Iterators,
        &[
            "GET_ITER",
            "FOR_ITER",
            "END_FOR",
            "POP_ITER",
            "GET_YIELD_FROM_ITER",
            "GET_AITER",
            "GET_ANEXT",
            "END_ASYNC_FOR",
            "CLEANUP_THROW",
            "GET_AWAITABLE",
            "SEND",
            "END_SEND",
        ],
    ),
    (
        OpGroup::Match,
        &["MATCH_SEQUENCE", "MATCH_MAPPING", "MATCH_KEYS", "MATCH_CLASS"],
    ),
    (
        OpGroup::Format,
        &[
            "FORMAT_SIMPLE",
            "CONVERT_VALUE",
            "FORMAT_WITH_SPEC",
            "SWAP",
            "COPY",
        ],
    ),
    (
        OpGroup::Exceptions,
        &[
            "PUSH_EXC_INFO",
            "POP_EXCEPT",
            "CHECK_EXC_MATCH",
            "RERAISE",
            "WITH_EXCEPT_START",
            "RAISE_VARARGS",
        ],
    ),
    (
        OpGroup::Imports,
        &["IMPORT_NAME", "IMPORT_FROM"],
    ),
    (
        OpGroup::Attributes,
        &["LOAD_ATTR", "STORE_ATTR", "DELETE_ATTR"],
    ),
    (
        OpGroup::Generators,
        &["RETURN_VALUE", "YIELD_VALUE", "RETURN_GENERATOR"],
    ),
];

/// 编号 → `(分派组, 名字)` 表（round 249 性能，A2-4）。
///
/// 表在**首次执行**时由 `DISPATCH_GROUPS` × `opcode::opcode(名字)` 建（名字是唯一真相 ⇒
/// 仍满足 `BC-50` 的"一律按名字分派、不依赖具体编号"✓）。`run_frame` 在循环外取一次表引用，
/// 每条指令只剩一次数组下标 ⇒ 不再 `opcode::opname()` ＋ 对 ~200 个字符串做 match ✗。
fn instruction_terms() -> &'static [Option<(OpGroup, &'static str)>; 256] {
    static TERMS: std::sync::OnceLock<[Option<(OpGroup, &'static str)>; 256]> =
        std::sync::OnceLock::new();
    TERMS.get_or_init(|| {
        let mut table: [Option<(OpGroup, &'static str)>; 256] = [None; 256];
        for (group, names) in DISPATCH_GROUPS {
            for name in *names {
                if let Some(number) = crate::opcode::opcode(name) {
                    if let Some(slot) = table.get_mut(number as usize) {
                        *slot = Some((*group, name));
                    }
                }
            }
        }
        table
    })
}


/// **显式帧栈的"一帧全部运行时状态"**（`PLAN §12.22` S2 的第一步）。
///
/// 把原先 `execute` 里的"装守卫 → 解码 → 跑循环"拆成可复用的一份：单帧运行仍与旧实现
/// **逐条等价**（守卫顺序／异常派发／生成器挂起都在同一位置），但状态现在能放进栈里——
/// 下一阶段"压帧＋回主循环"（脚本调用不吃原生栈）就以此为底座。
/// **A-2a**：`SEND` 命中生成器时压进来的**委托帧**记账。
///
/// 委托帧与脚本调用帧共用同一个 [`FrameSlot`]／`execute_stack`：让出值回填父帧继续父帧的
/// `YIELD_VALUE`、返回时回填并跳 `END_SEND`、异常按 `SEND` 偏移走父帧异常表；**每帧不新开
/// 原生 `execute`**（因此不吃 D1；深度计 `recursion_limit`）。
/// **A-4 P3c**：委托帧的**完成语义**。
#[derive(Clone, Copy)]
pub(crate) enum DelegateMode {
    /// `yield from`（A-2a）：让出 ⇒ 父帧继续；返回 ⇒ 返回值压父帧并跳 `END_SEND`。
    Send { return_target: usize },
    /// `FOR_ITER` 命中生成器：让出 ⇒ 值压父帧、父帧继续；返回 ⇒ 压 NULL 占位并跳耗尽目标。
    ForIter { jump_target: usize },
    /// `next(gen)`：让出 ⇒ 值即 CALL 结果；返回 ⇒ `StopIteration(返回值)`（带 default 时压默认值）。
    Next,
}

struct DelegateSlot {
    /// 被委托的生成器（本槽持有一份引用：出栈时清 `running`、按需标 `finished` 并归还）。
    generator: NonNull<Header>,
    /// 完成语义（`Send`／`ForIter`／`Next`）。
    mode: DelegateMode,
}

/// 显式帧栈：进入子帧时接管当前函数对象，出帧时恢复。
struct CurrentFunctionGuard<'a> {
    instance: &'a Instance,
    previous: Option<NonNull<Header>>,
}

impl Drop for CurrentFunctionGuard<'_> {
    fn drop(&mut self) {
        self.instance.set_current_function(self.previous);
    }
}

struct FrameSlot<'a> {
    /// 本帧的全局映射守卫（`globals()`；`Drop` 恢复调用者那份）。同 globals 时省略（B Phase2）。
    _globals_guard: Option<CurrentGlobalsGuard<'a>>,
    /// 当前帧守卫（`sys._getframe()`；`Drop` 恢复）。轻量槽只改 `current_frame`、不链 `f_back`／不 `push_frame`。
    _frame_guard: FrameChainGuard<'a>,
    /// 异常状态守卫（`Drop` 截回入口深度）。
    _exception_guard: ExceptionStateGuard<'a>,
    /// 帧自身（本槽持有一份引用）。
    frame: Owned<'a, Frame>,
    /// 本帧的解码器（位置跨"让出／恢复"保留）。
    ///
    /// **SAFETY 依据**：`Decoder` 借用的 `co_code` 字节由 `frame` 持有的 code object 保活
    /// （`BC-42`），而 `FrameSlot` 的存活期不超过 `frame` 的引用期 ⇒ 借用合法。
    decoder: Decoder<'a>,
    /// 恢复点上的"待抛异常"（`throw`／`close`）。
    forced_raise: Option<NonNull<Header>>,
    /// 本帧**最近一条指令的字节偏移**（S2 的 CALL 展开要在调用者这一偏移上派发异常）。
    call_offset: usize,
    /// **A-2a**：`Some` ⇒ 本槽是 `SEND` 内联的**生成器委托帧**（不是脚本调用帧）。
    delegate: Option<DelegateSlot>,
    /// **A-4 P0**：`true` ⇒ 本槽是某条 opcode 的**挂起子调用帧**（返回值要进父帧续点 `memo`，
    /// 不能像 S2 那样直接压父帧值栈）。
    resume_op: bool,
    /// **A-4 P2**：`Some` ⇒ 本槽是"类实例化 `__init__`"的完成帧：子帧返回值必须是 `None`，
    /// CALL 的结果是这个已建好的实例（本槽持有它那一份引用）。
    override_result: Option<NonNull<Header>>,
    /// **A-4 P3**：`Some` ⇒ 本槽是 `next(obj, default)` 的 `__next__` 帧：`StopIteration` 由本槽
    /// 吞掉并压这个默认值（本槽持有它那一份引用）。
    next_default: Option<NonNull<Header>>,
    /// **A-4 P4**：`Some(protocol)` ⇒ 本槽是 `repr`／`str` 的文本 dunder 帧：返回值必须是 `str`。
    text_label: Option<crate::frame::TextProtocol>,
    /// **A-4 P4b-2**：本槽是 A-1 worklist 的元素 `__repr__` 子帧（返回后续跑 worklist）。
    native_child: bool,
    /// 本槽执行期间的当前函数（deferred frame）。
    function_guard: Option<CurrentFunctionGuard<'a>>,
}

impl<'a> FrameSlot<'a> {
    fn new(instance: &'a Instance, frame: Owned<'a, Frame>) -> Result<Self, ExecError> {
        Self::new_with_chain(instance, frame, /* light */ true)
    }

    /// 建执行槽；`light` 时省 `f_back`／`push_frame`（B Phase2 真轻量路径，非 round 329 假轻量）。
    fn new_with_chain(
        instance: &'a Instance,
        frame: Owned<'a, Frame>,
        light: bool,
    ) -> Result<Self, ExecError> {
        let code_header = frame.get().code().expect("BC-42：帧必须持有 code object");
        // SAFETY: 帧持有一份对 code object 的引用（BC-42），且本槽的 `frame` 字段活到槽结束。
        let code: &'a CodeObject = unsafe { &*code_header.as_ptr().cast::<CodeObject>() };
        // **BC-47**：挂起的帧（生成器／await）从**恢复点**接着跑。
        if frame.get().is_suspended() {
            frame.get().resume()?;
        }
        let forced_raise = frame.get().take_pending_raise();
        let globals = frame.get().globals().or_else(|| frame.get().namespace());
        let globals_guard = if globals == instance.current_globals() {
            None
        } else {
            Some(CurrentGlobalsGuard::install(instance, globals))
        };
        let frame_header: NonNull<Header> = frame.as_ptr().cast::<Header>();
        // 生成器／追踪／已挂起 ⇒ 必须全量帧链；其余普通脚本 CALL 走轻量。
        let use_light = light
            && !frame.get().trace_active()
            && frame.get().generator().is_none()
            && !frame.get().is_suspended()
            && instance.global_trace_is_none()
            && instance.global_profile_is_none();
        let frame_guard = if use_light {
            FrameChainGuard::light(instance, Some(frame_header))
        } else {
            FrameChainGuard::full(instance, Some(frame_header))
        };
        let exception_guard = ExceptionStateGuard::install(instance);
        let mut decoder = Decoder::new(code.code());
        decoder.set_position(frame.get().instruction_pointer());
        Ok(Self {
            _globals_guard: globals_guard,
            _frame_guard: frame_guard,
            _exception_guard: exception_guard,
            frame,
            decoder,
            forced_raise,
            call_offset: 0,
            delegate: None,
            resume_op: false,
            override_result: None,
            next_default: None,
            text_label: None,
            native_child: false,
            function_guard: None,
        })
    }

    /// **A-2a**：建一个**委托帧**。`generator`／`sent` 的**新引用**由本函数接手
    /// （任何失败路径都归还，不在半途泄引用）。
    fn new_delegate(
        instance: &'a Instance,
        frame: Owned<'a, Frame>,
        generator: NonNull<Header>,
        sent: NonNull<Header>,
        mode: DelegateMode,
    ) -> Result<Self, ExecError> {
        let mut slot = match Self::new_with_chain(instance, frame, /* light */ false) {
            Ok(slot) => slot,
            Err(error) => {
                // SAFETY: 两个都是调用方交来的新引用，本函数未接手成功 ⇒ 归还。
                unsafe {
                    instance.release_object(sent.as_ptr());
                    instance.release_object(generator.as_ptr());
                }
                return Err(error);
            }
        };
        // "送进去的值"交给内层帧值栈（`Frame::push` 接手**新引用**；失败时引用还在我们手里）。
        if let Err(error) = slot.frame.get().push(sent) {
            // SAFETY: push 失败没有接手 sent；generator 也尚未交给任何地方。
            unsafe {
                instance.release_object(sent.as_ptr());
                instance.release_object(generator.as_ptr());
            }
            return Err(error.into());
        }
        slot.delegate = Some(DelegateSlot { generator, mode });
        Ok(slot)
    }

    /// **A-2a**：收掉委托帧的生成器记账（出栈时调用）。
    ///
    /// * `finished`：内层**返回／异常**（生成器就此作废）⇒ 置 `finished`；
    ///   让出（yield）则只清 `running`、生成器保持挂起。
    /// * 同时归还本槽持有的那份生成器引用。
    fn finish_delegate(&mut self, instance: &Instance, finished: bool) {
        let Some(delegate) = self.delegate.take() else {
            return;
        };
        // SAFETY: 本槽持有一份引用，生成器存活。
        let object = unsafe { &*delegate.generator.as_ptr().cast::<GeneratorObject>() };
        object.set_running(false);
        if finished {
            object.mark_finished();
        }
        // SAFETY: 归还本槽那一份引用。
        unsafe { instance.release_object(delegate.generator.as_ptr()) };
    }
}

/// 单帧跑一次"直到返回／让出／异常"（异常直接以 `Err(Raised)` 交回调用者）。
enum FrameEvent<'a> {
    Return(Value<'a>),
    Yield(NonNull<Header>),
}

/// **W5-1**：取下一条指令。命中预解码表就跳过字节解码；缺项/异常回落 `Decoder`。
#[inline]
fn fetch_instruction(
    decoded: Option<&[Option<Instruction>]>,
    decoder: &mut Decoder,
) -> Result<Option<Instruction>, DecodeError> {
    if let Some(decoded) = decoded {
        let position = decoder.position();
        if let Some(instruction) = decoded.get(position).copied().flatten() {
            decoder.set_position(instruction.offset + instruction.size);
            return Ok(Some(instruction));
        }
    }
    decoder.next_instruction()
}

fn run_frame<'a>(
    instance: &'a Instance,
    slot: &mut FrameSlot<'a>,
) -> Result<FrameEvent<'a>, ExecError> {
    let code_header = slot.frame.get().code().expect("BC-42：帧必须持有 code object");
    // SAFETY: 帧存活，code object 由其持有。
    let code: &'a CodeObject = unsafe { &*code_header.as_ptr().cast::<CodeObject>() };
    let frame = &slot.frame;
    // **ADR-006／`DESIGN-JIT` §4.3**：JIT 接缝**只在帧起点**问一次（`ip == 0` 且未挂起）。
    // 关态（默认）这里只多一次 `Cell::get()`（`G9` 的 off-path 成本）；`Compiled` 的返回值
    // 与解释器自己跑完 `RETURN_VALUE` 走**同一条**收编路径（下面的 `FrameEvent::Return` 消费方）。
    if let Some(entry) = instance.jit_entry() {
        let current = frame.get();
        if !code.jit_skip() && current.instruction_pointer() == 0 && !current.is_suspended() {
            match entry(instance, code, current) {
                crate::JitOutcome::Compiled(value) => return Ok(FrameEvent::Return(value)),
                // 异常已由 JIT 的调用 helper 保活 ⇒ 直接交给上层，**不再回落重跑**。
                crate::JitOutcome::Raised(error) => return Err(error),
                crate::JitOutcome::Fallback => {}
            }
        }
    }
    crate::executor::quickening::ensure(instance, code);
    // **W4b-1**：计划建好后不可变；无融合的 code 完全跳过 `try_execute`。
    let quick_plan = code.quick_plan_ptr();
    let quick_active = quick_plan.filter(|plan| unsafe { &**plan }.has_any);
    let quick_blocks = quick_plan.filter(|plan| unsafe { &**plan }.has_blocks);
    // **W5-1**：计划里同时带一份按码元偏移预解码的指令表；`co_code`/`dis` 不变。
    // SAFETY: 计划装好后不再变更（`decoded` 只读）。
    let decoded_plan = quick_plan.map(|plan| unsafe { &(*plan).decoded });
    let slot_trace = slot_trace_enabled();
    // **每实例内存配额**（`OM-3` 扩，沙箱硬需求）：配额为 0（默认宿主）时只多读一次 `Cell`
    // （在循环外读一次本地量 ⇒ 每条指令只剩一个分支 ✓）；命中位由分配器置、这里**取走**并抛
    // 可捕获的 `MemoryError`（不 abort ✗）。处理块／`finally` 照常能跑 ✓。
    let memory_limit = instance.memory_limit();
    // 分派表在循环外取一次（`OnceLock` 原子读不再落到每条指令上）。
    let terms = instruction_terms();
    loop {
        let Some(instruction) = fetch_instruction(decoded_plan.map(|v| &**v), &mut slot.decoder)? else {
            break;
        };
        // **`throw`／`close` 的待抛异常**（恢复点上有就按本帧异常表派发 ✓；先前被本轮配额
        // 改动误删，此处恢复 ✓）。
        if let Some(exception) = slot.forced_raise.take() {
            // `take_pending_raise` 交回的是**一份裸引用**（帧的待抛槽）⇒ 交给 RAII 守卫接管。
            dispatch_raise(
                instance,
                frame.get(),
                code.exceptiontable(),
                frame.get().instruction_pointer() * 2,
                crate::raise_guard::RaiseRef::from_owned(instance, exception),
                &mut slot.decoder,
            )?;
            continue;
        }
        if memory_limit != 0 {
            // **按参照语义派发**（可捕获 ✓）：走异常表（与普通运行时异常同一路径），不能直接
            // `return Err`（那会越过 Python 层 `except` ✗）。抛错时会抬高水位一档 slack，让处理块
            // 能继续分配／清理（见 `Instance::memory_budget_error` ✓）。
            match instance.enforce_memory_quota() {
                Ok(()) => {}
                Err(ExecError::Raised { exception }) => {
                    dispatch_raise(
                        instance,
                        frame.get(),
                        code.exceptiontable(),
                        instruction.offset * 2,
                        exception,
                        &mut slot.decoder,
                    )?;
                    continue;
                }
                Err(other) => return Err(other),
            }
        }
        // **`AB-5`①**：宿主请求中断后就地停手（每条指令查一次，按实例存，`CX-3`）。
        if instance.interrupted() {
            return Err(ExecError::Interrupted);
        }
        let opcode_number = instruction.opcode;
        frame.get().set_instruction_pointer(instruction.offset);
        if let Some(plan) = quick_active {
            // SAFETY: 计划装好后不再变更（条目只读，hit 为 Cell）。
            let plan = unsafe { &*plan };
            if quick_blocks.is_some()
                && crate::executor::quickening::try_block(
                    instance,
                    frame.get(),
                    code,
                    plan,
                    instruction.offset,
                    &mut slot.decoder,
                )?
            {
                continue;
            }
            if crate::executor::quickening::try_execute(
                instance,
                frame.get(),
                code,
                plan,
                instruction.offset,
                &mut slot.decoder,
            )? {
                continue;
            }
        }
        slot.call_offset = instruction.offset;
        // **本地追踪的 `'line'` 事件**（round 181）：只有 `f_trace` 被设成可调用值时
        // `trace_active` 才为真 ⇒ 未启用时只多读一个 `Cell<bool>` ✓（实测开销在噪声内）。
        if frame.get().trace_active() {
            trace_line_event(instance, frame, code)?;
        }
        let oparg = instruction.oparg as usize;

        // **BC-50：仍按名字分派，禁止依赖具体编号** —— 但每条指令只做一次**静态表查**：
        // 编号 → (分派组, 名字)（表由名字建 ✓）；不再 `opname()` ＋ 对 ~200 个名字做字符串 match ✗
        //（round 249 性能，A2-4）。
        let Some((group, name)) = terms[opcode_number as usize] else {
            return Err(ExecError::NotImplemented { opcode: opcode_number });
        };

        // 把"一条指令"的执行包进闭包：这样异常能被这里接住并派发到处理块（BC-60 ①）。
        // 闭包返回 `Option<Value>`：`Some` 表示这条指令结束了整个执行（`RETURN_VALUE`）。
        let outcome = (|| -> Result<Step<'a>, ExecError> {
        match group {
            OpGroup::Calls => return step_calls::step_calls(instance, frame, oparg, opcode_number, name),
            OpGroup::Misc => return step_misc::step_misc(instance, frame, oparg, name),
            OpGroup::Checks => return step_checks::step_checks(instance, frame, oparg, opcode_number, name),
            OpGroup::Names => return step_names::step_names(instance, frame, code, oparg, opcode_number, name),
            OpGroup::Locals => return step_locals::step_locals(instance, frame, code, oparg, opcode_number, name, slot_trace),
            OpGroup::Operators => return step_operators::step_operators(instance, frame, oparg, opcode_number, name),
            OpGroup::Jumps => return step_jumps::step_jumps(instance, frame, &mut slot.decoder, &instruction, opcode_number, name),
            OpGroup::Containers => return step_containers::step_containers(instance, frame, code, oparg, opcode_number, name),
            OpGroup::Iterators => return step_iterators::step_iterators(instance, frame, &mut slot.decoder, &instruction, opcode_number, name),
            OpGroup::Match => return step_match::step_match(instance, frame, oparg, opcode_number, name),
            OpGroup::Format => return step_format::step_format(instance, frame, oparg, opcode_number, name),
            OpGroup::Exceptions => return step_exceptions::step_exceptions(instance, frame, oparg, opcode_number, name),
            OpGroup::Imports => return step_imports::step_imports(instance, frame, code, oparg, opcode_number, name),
            OpGroup::Attributes => return step_attributes::step_attributes(instance, frame, code, oparg, opcode_number, name),
            OpGroup::Generators => return step_generators::step_generators(instance, frame, code, &instruction, name),
        }
        })();

        match outcome {
            Ok(Step::Return(value)) => return Ok(FrameEvent::Return(value)),
            Ok(Step::Yield(value)) => {
                // **生成器挂起 ⇒ 断开 `f_back`**（round 119 真 leak 修）：参照里挂起期间
                // `gi_frame.f_back is None` ✓；本层先前保留 f_back 的**强引用** ⇒ 生成器帧把
                // "创建它的调用者帧"钉住 ⇒ `帧 → 类 → 类型字典 → __del__ 闭包 cell → 生成器 → 帧`
                // 成环，且类的 rc 永远多 1（实测 `class A(UserList)` 的 A `rc=2`、referrer 正是
                // `frame(wrapper)`）⇒ `test_userlist.test_free_after_iterating` 收不掉 ✗。
                if let Some(parent) = frame.get().take_f_back() {
                    // SAFETY: f_back 那份由本帧持有，这里交还。
                    unsafe { instance.release_object(parent.as_ptr()) };
                }
                return Ok(FrameEvent::Yield(value));
            }
            Ok(Step::Continue) => {}
            Err(ExecError::Raised { exception }) => {
                // BC-60 ①：按异常表回退值栈到 `depth`、按 `lasti` 压最后一条指令偏移、
                // 压异常实例、跳到处理块入口（实测：入口就是 `PUSH_EXC_INFO` 那条指令）。
                // **显式帧栈（S2）**：本帧处理不了 ⇒ 原样把异常交回驱动（由它弹帧并在调用者
                // 的 `CALL` 偏移上重新派发；与递归版的 `Err(Raised)` 上抛同义）。
                dispatch_raise(
                    instance,
                    frame.get(),
                    code.exceptiontable(),
                    instruction.offset * 2,
                    exception,
                    &mut slot.decoder,
                )?;
            }
            Err(other) => {
                // **帧错误现场**（round 205 诊断）：`PYAWA_FRAME_ERR_DEBUG=1` 时打当前帧
                // （code 名／指令偏移／栈深）与 `f_back` 链，用来定位"哪条字节码把栈弹空" ✓。
                {
                    static FRAME_ERR_DEBUG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
                    if crate::diag::flag_cached("PYAWA_FRAME_ERR_DEBUG", &FRAME_ERR_DEBUG) {
                        if matches!(other, ExecError::Frame(_)) {
                            let mut names: Vec<String> = Vec::new();
                            names.push(format!(
                                "{}@{} stack={}",
                                code.name(),
                                frame.get().instruction_pointer(),
                                frame.get().depth()
                            ));
                            let mut cursor = frame.get().f_back();
                            while let Some(parent) = cursor {
                                // SAFETY: f_back 链上的帧由各自持有者保活。
                                let parent_frame = unsafe { &*parent.as_ptr().cast::<Frame>() };
                                let name = parent_frame
                                    .code()
                                    .map(|code| unsafe {
                                        &*code.as_ptr().cast::<crate::code::CodeObject>()
                                    })
                                    .map(|code| code.name().to_owned())
                                    .unwrap_or_default();
                                names.push(format!(
                                    "{name}@{}",
                                    parent_frame.instruction_pointer()
                                ));
                                cursor = parent_frame.f_back();
                            }
                            eprintln!("[frame-err] {other:?} 链={names:?}");
                        }
                    }
                }
                return Err(other);
            }
        }
    }
    Err(ExecError::FellOffEnd)
}

pub fn execute<'a>(
    instance: &'a Instance,
    frame: &Owned<'a, Frame>,
) -> Result<ExecOutcome<'a>, ExecError> {
    // **原生递归守卫**（`PLAN §12.22` S2）：嵌套的 `execute` 只来自"原生（内建回调）→ 脚本"
    // 这条链；脚本→脚本调用走下面的**显式帧栈**（不吃原生栈）⇒ 这里防的是回调递归把栈顶穿。
    if !instance.enter_native_execute() {
        return Err(instance.raise_builtin_error(
            "RecursionError",
            "maximum recursion depth exceeded",
        ));
    }
    let result = execute_stack(instance, frame);
    instance.leave_native_execute();
    result
}

/// **JIT 帧 runner 接缝**（第二层/自调用）：调用方已完成参数绑定与帧创建，
/// 这里安装当前帧并交给 JIT 入口；`Fallback` 返回 `Ok(None)`，由调用方再走解释器。
///
/// 不负责 native 深度记账（那是 `execute` 的职责）；调用方必须已经做完递归深度守卫。
/// 这是把 `call_callable` 的函数执行尾段抽成 runner 的核心接口，后续 native self-call 使用。
pub fn execute_with_jit_runner<'a>(
    instance: &'a Instance,
    frame: &Owned<'a, Frame>,
    runner: crate::JitEntryFn,
) -> Result<Option<crate::Value<'a>>, ExecError> {
    let Some(code_header) = frame.get().code() else {
        return Ok(None);
    };
    // SAFETY: 帧持有 code object 的引用，存活到本次调用返回。
    let code = unsafe { &*code_header.as_ptr().cast::<crate::CodeObject>() };
    // 直接自调用走轻量帧链（与 execute_stack 的普通脚本帧一致），仍接 f_back/current_frame。
    let guard = FrameChainGuard::light(instance, Some(frame.as_ptr().cast::<crate::Header>()));
    let outcome = runner(instance, code, frame.get());
    drop(guard);
    match outcome {
        crate::JitOutcome::Compiled(value) => Ok(Some(value)),
        crate::JitOutcome::Raised(error) => Err(error),
        crate::JitOutcome::Fallback => Ok(None),
    }
}

/// **显式帧栈驱动**（`PLAN §12.22` S2）：单次 `execute` 里脚本→脚本调用不再递归——
/// `call_callable` 把**准备完毕的帧**以 [`ExecError::DeferredScriptCall`] 交回，这里压栈继续
/// 跑；`RETURN` 时弹帧、把返回值压回父帧值栈；异常时逐帧弹、在**调用者的 `CALL` 偏移**上走
/// 它自己的异常表（与递归版的 `Err(Raised)` 上抛逐层同义，含逐帧 `traceback` 补链）。
/// **A-4 P2**：`__init__` 返回非 `None` 的参照报错
/// （`TypeError: __init__() should return None, not '<类型>'`）。
pub(crate) fn init_return_type_error(
    instance: &Instance,
    value: NonNull<Header>,
) -> ExecError {
    let name = instance.type_name(instance.type_of(value)).to_owned();
    instance.raise_builtin_error(
        "TypeError",
        &format!("__init__() should return None, not '{name}'"),
    )
}

/// **把异常派发进某一帧自己的异常表**（`pending_raise` 路径与 A-4 P2 的
/// `__init__` 返回非 `None` 路径共用；都按该帧最近一条指令的偏移 `call_offset`）。
impl crate::frame::NativePlan {
    /// **A-4 P5a-1b**：native 多步续跑的统一入口。`raw` 是子帧返回值新引用（本方法消费）。
    fn resume(
        self,
        instance: &Instance,
        parent: &mut FrameSlot<'_>,
        raw: NonNull<Header>,
    ) -> crate::frame::NativeStep {
        let states = match self {
            crate::frame::NativePlan::Repr(states) => states,
            crate::frame::NativePlan::Sort(job) => {
                // 子帧返回 `right < left` 的 bool（或 NotImplemented ⇒ 有限回退到 order_of）。
                let pending = job
                    .state
                    .as_ref()
                    .and_then(|state| state.pending_keys());
                let outcome = if raw == instance.not_implemented() {
                    match pending {
                        Some((right_key, left_key)) => match instance.order_of(right_key, left_key) {
                            Ok(Some(core::cmp::Ordering::Less)) => Ok(true),
                            Ok(Some(_)) => Ok(false),
                            Ok(None) => Err(instance.raise_builtin_error(
                                "TypeError",
                                &format!(
                                    "'<' not supported between instances of '{}' and '{}'",
                                    instance.type_name(instance.type_of(right_key)),
                                    instance.type_name(instance.type_of(left_key))
                                ),
                            )),
                            Err(error) => Err(error),
                        },
                        None => Err(instance.raise_builtin_error(
                            "SystemError",
                            "sort 挂起缺少比较对",
                        )),
                    }
                } else {
                    instance.truthiness_of(raw)
                };
                // SAFETY: raw 归驱动归还。
                unsafe { instance.release_object(raw.as_ptr()) };
                let decision = match outcome {
                    Ok(decision) => decision,
                    Err(error) => {
                        job.release(instance);
                        return native_error_step(instance, parent, error);
                    }
                };
                return match crate::builtin_objects::key_store::drive_sort(
                    instance, job, Some(decision),
                ) {
                    Ok(value) => crate::frame::NativeStep::Done(value),
                    Err(ExecError::DeferredScriptCall {
                        frame,
                        result_override,
                        next_default,
                        text_label,
                        native_child: true,
                    }) => crate::frame::NativeStep::Child {
                        frame,
                        override_result: result_override,
                        next_default,
                        text_label,
                    },
                    Err(error) => native_error_step(instance, parent, error),
                };
            }
            crate::frame::NativePlan::ChainNext { plan, default } => {
                return match crate::executor::iter_advance::resume_next_filterlike(
                    instance, plan, default, raw,
                ) {
                    Ok(value) => crate::frame::NativeStep::Done(value),
                    Err(ExecError::DeferredScriptCall {
                        frame,
                        result_override,
                        next_default,
                        text_label,
                        native_child: true,
                    }) => crate::frame::NativeStep::Child {
                        frame,
                        override_result: result_override,
                        next_default,
                        text_label,
                    },
                    Err(error) => native_error_step(instance, parent, error),
                };
            }
            crate::frame::NativePlan::DictUpdate(plan) => {
                return match crate::builtin::dict::resume_dict_update(instance, plan, raw) {
                    Ok(value) => crate::frame::NativeStep::Done(value),
                    Err(ExecError::DeferredScriptCall {
                        frame,
                        result_override,
                        next_default,
                        text_label,
                        native_child: true,
                    }) => crate::frame::NativeStep::Child {
                        frame,
                        override_result: result_override,
                        next_default,
                        text_label,
                    },
                    Err(error) => native_error_step(instance, parent, error),
                };
            }
            crate::frame::NativePlan::Print(plan) => {
                return match crate::executor::print_plan::resume_print(instance, plan, raw) {
                    Ok(()) => crate::frame::NativeStep::Done(
                        instance.retain(instance.singletons().none()),
                    ),
                    Err(ExecError::DeferredScriptCall {
                        frame,
                        result_override,
                        next_default,
                        text_label,
                        native_child: true,
                    }) => crate::frame::NativeStep::Child {
                        frame,
                        override_result: result_override,
                        next_default,
                        text_label,
                    },
                    Err(error) => native_error_step(instance, parent, error),
                };
            }
            crate::frame::NativePlan::Key(plan) => {
                return match crate::builtin_objects::key_store::advance_key_plan(
                    instance, plan, Some(raw),
                ) {
                    Ok(value) => crate::frame::NativeStep::Done(value),
                    Err(ExecError::DeferredScriptCall {
                        frame,
                        result_override,
                        next_default,
                        text_label,
                        native_child: true,
                    }) => crate::frame::NativeStep::Child {
                        frame,
                        override_result: result_override,
                        next_default,
                        text_label,
                    },
                    Err(error) => native_error_step(instance, parent, error),
                };
            }
        };
        // 先校验元素返回值（失败也要清 worklist：释放容器/摘 guard）。
        let text = match crate::builtin_objects::repr_worklist::repr_value_text(instance, raw) {
            Ok(text) => text,
            Err(error) => {
                for state in states {
                    state.release(instance);
                }
                return native_error_step(instance, parent, error);
            }
        };
        let mut states = states;
        let mut text = text;
        loop {
            match crate::builtin_objects::repr_worklist::continue_worklist(
                instance, states, text,
            ) {
                Ok(crate::builtin_objects::repr_worklist::ReprContinuation::Done(done)) => {
                    parent.frame.get().finish_suspension(instance);
                    return crate::frame::NativeStep::Done(instance.new_str(&done));
                }
                Ok(crate::builtin_objects::repr_worklist::ReprContinuation::NeedChild {
                    states: next,
                    dunder,
                    this,
                }) => {
                    parent
                        .frame
                        .get()
                        .set_native_plan(crate::frame::NativePlan::Repr(next));
                    parent
                        .frame
                        .get()
                        .set_call_completion(crate::frame::CallCompletion::NativeChild);
                    match crate::executor::call::call_callable(
                        instance,
                        dunder,
                        this,
                        Vec::new(),
                        Vec::new(),
                        0,
                    ) {
                        Err(ExecError::DeferredScriptCall {
                            frame: next_frame,
                            result_override,
                            next_default,
                            text_label,
                            native_child: true,
                        }) => {
                            return crate::frame::NativeStep::Child {
                                frame: next_frame,
                                override_result: result_override,
                                next_default,
                                text_label,
                            };
                        }
                        Err(error) => {
                            parent.frame.get().clear_call_completion(instance);
                            parent.frame.get().clear_native_plan(instance);
                            return native_error_step(instance, parent, error);
                        }
                        Ok(value) => {
                            parent.frame.get().clear_call_completion(instance);
                            let next_text =
                                match crate::builtin_objects::repr_worklist::repr_value_text(
                                    instance, value,
                                ) {
                                    Ok(text) => text,
                                    Err(error) => {
                                        parent.frame.get().clear_native_plan(instance);
                                        return native_error_step(instance, parent, error);
                                    }
                                };
                            text = next_text;
                            let plan = parent
                                .frame
                                .get()
                                .take_native_plan()
                                .expect("刚存过");
                            states = match plan {
                                crate::frame::NativePlan::Repr(states) => states,
                                crate::frame::NativePlan::Key(_)
                                | crate::frame::NativePlan::Sort(_)
                                | crate::frame::NativePlan::ChainNext { .. }
                                    | crate::frame::NativePlan::Print(_)
                                    | crate::frame::NativePlan::DictUpdate(_) => {
                                    unreachable!("repr path 不会拿到 Key/SortPlan")
                                }
                            };
                        }
                    }
                }
                Err(error) => {
                    parent.frame.get().clear_native_plan(instance);
                    return native_error_step(instance, parent, error);
                }
            }
        }
    }
}

/// **A-4 P5a-1b**：把续跑里的异常按"父帧异常表 → pending_raise"统一成 [`NativeStep`]。
fn native_error_step(
    instance: &Instance,
    parent: &mut FrameSlot<'_>,
    error: ExecError,
) -> crate::frame::NativeStep {
    match dispatch_into_parent(instance, parent, error) {
        Ok(None) => crate::frame::NativeStep::Handled,
        Ok(Some(exception)) => crate::frame::NativeStep::Error(ExecError::Raised { exception }),
        Err(other) => crate::frame::NativeStep::Error(other),
    }
}

/// **A-4 P4b-2**：把子帧异常派发进父帧；返回 `Some(异常)` 表示父帧也没接住、要继续上抛。
fn dispatch_into_parent(
    instance: &Instance,
    parent: &mut FrameSlot<'_>,
    error: ExecError,
) -> Result<Option<crate::raise_guard::RaiseRef>, ExecError> {
    match error {
        ExecError::Raised { exception } => match dispatch_into_frame(instance, parent, exception) {
            Ok(()) => Ok(None),
            Err(ExecError::Raised { exception }) => Ok(Some(exception)),
            Err(other) => Err(other),
        },
        other => Err(other),
    }
}

fn dispatch_into_frame(
    instance: &Instance,
    slot: &mut FrameSlot<'_>,
    exception: crate::raise_guard::RaiseRef,
) -> Result<(), ExecError> {
    let code_header = slot
        .frame
        .get()
        .code()
        .expect("BC-42：帧必须持有 code object");
    // SAFETY: 帧持有 code object 的引用，帧在本槽存活期间有效。
    let code: &CodeObject = unsafe { &*code_header.as_ptr().cast::<CodeObject>() };
    let offset = slot.call_offset;
    runtime::attach_traceback(instance, exception.get());
    dispatch_raise(
        instance,
        slot.frame.get(),
        code.exceptiontable(),
        offset * 2,
        exception,
        &mut slot.decoder,
    )
}

fn execute_stack<'a>(
    instance: &'a Instance,
    frame: &Owned<'a, Frame>,
) -> Result<ExecOutcome<'a>, ExecError> {
    let mut stack: Vec<FrameSlot<'a>> = Vec::new();
    stack.push(FrameSlot::new(instance, frame.clone())?);
    let mut pending_raise: Option<crate::raise_guard::RaiseRef> = None;
    loop {
        // **异常展开**：把"刚抛出的帧"弹出（守卫恢复到调用者），补一条 traceback，然后交给
        // 调用者自己的异常表；处理不了就把异常记回 `pending_raise` 继续往上一层弹。
        if let Some(exception) = pending_raise.take() {
            let is_base = stack.len() == 1;
            let mut child = stack.pop().expect("栈里至少有一帧");
            if !is_base {
                // 只有**延迟帧**在 `call_callable` 里记过 `enter_call`（底帧由它的调用方记）。
                instance.leave_call();
            }
            // **A-2a**：异常逃出委托帧 ⇒ 生成器作废（置 finished／清 running／还引用）。
            // **A-4 P3c**：先记下委托语义与"是否 CO_ITERABLE_COROUTINE"（`finish_delegate` 会
            // 清掉 delegate 字段）。
            let delegate_mode = child.delegate.as_ref().map(|delegate| delegate.mode);
            let delegate_iterable_coroutine = child.delegate.as_ref().is_some_and(|delegate| {
                // SAFETY: delegate.generator 由本槽持有，存活。
                let object = unsafe { &*delegate.generator.as_ptr().cast::<GeneratorObject>() };
                let frame_header = object.frame();
                // SAFETY: 帧由生成器持有，存活。
                let frame = unsafe { &*frame_header.as_ptr().cast::<Frame>() };
                frame
                    .code()
                    .map(|code| unsafe { code.cast::<CodeObject>().as_ref() }.flags() & 0x100 != 0)
                    .unwrap_or(false)
            });
            child.finish_delegate(instance, true);
            let resume_op = child.resume_op;
            if let Some(overridden) = child.override_result.take() {
                // **A-4 P2**：实例化 `__init__` 失败 ⇒ 预建实例的那份引用归还。
                // SAFETY: 这份由本槽持有。
                unsafe { instance.release_object(overridden.as_ptr()) };
            }
            let next_default = child.next_default.take();
            let native_child = child.native_child;
            drop(child);
            if native_child {
                let parent_slot = stack.last_mut().expect("上面已判非空");
                parent_slot.frame.get().clear_native_plan(instance);
            }
            let mut exception = exception;
            if matches!(delegate_mode, Some(DelegateMode::Next)) && delegate_iterable_coroutine {
                // **A-4 P3c**：与 `resume_generator` 的 CO_ITERABLE_COROUTINE 分支同口径：
                // 体里逃出的 `StopIteration` ⇒ `RuntimeError: generator raised StopIteration`
                // （带 cause／context）。
                // SAFETY: exception 是存活对象。
                let raised = unsafe { exception.get().as_ref() }.ty();
                let stop = instance.hot_type(HotId::StopIteration).expect("StopIteration 已登记");
                if instance.is_subtype(raised, stop) {
                    let message = "generator raised StopIteration";
                    let wrapper = crate::builtin_objects::exception_instance(
                        instance,
                        "RuntimeError",
                        vec![instance.new_str(message)],
                    );
                    // 原异常给 cause／context 各一份（外加错误自己那份 ⇒ 先加两份）。
                    // SAFETY: exception 存活。
                    unsafe {
                        instance.incref_object(exception.get().as_ptr());
                        instance.incref_object(exception.get().as_ptr());
                    }
                    let _ = crate::builtin_objects::ExceptionObject::set_cause_context_suppress(
                        instance,
                        wrapper,
                        Some(exception.get()),
                        Some(exception.get()),
                        true,
                    );
                    exception.discard();
                    exception = crate::raise_guard::RaiseRef::from_owned(instance, wrapper);
                }
            }
            if stack.is_empty() {
                // 底帧没接住 ⇒ 交回 `call_callable`（它会按"调用者上下文"补链并上抛）。
                return Err(ExecError::Raised { exception });
            }
            if let Some(default) = next_default {
                // **A-4 P3**：`next(obj, default)` 的子帧抛异常 ⇒ 只有 `StopIteration` 被吞掉
                // （CALL 结果压 `default`）；其它异常照常派发（默认值归还）。
                let stop = instance
                    .hot_type(HotId::StopIteration)
                    .expect("StopIteration 已登记");
                let raised = unsafe { exception.get().as_ref() }.ty();
                if instance.is_subtype(raised, stop) {
                    exception.discard();
                    let parent_slot = stack.last_mut().expect("上面已判非空");
                    if let Err(error) = parent_slot.frame.get().push(default) {
                        // SAFETY: push 失败 ⇒ 默认值那份归本驱动归还。
                        unsafe { instance.release_object(default.as_ptr()) };
                        return Err(error.into());
                    }
                    continue;
                }
                // SAFETY: 不是 StopIteration ⇒ 默认值归还，异常照常派发。
                unsafe { instance.release_object(default.as_ptr()) };
            }
            if resume_op {
                let parent_slot = stack.last_mut().expect("上面已判非空");
                // **A-4 P3**：`for`／`next` 的耗尽捕获：子帧 `StopIteration` 不派发，存进父帧续点、
                // 回卷到挂起指令重放（handler 会把"已耗尽"翻成 FOR_ITER 的跳转／next 的默认值）。
                if parent_slot.frame.get().captures_stop_iteration() {
                    let stop = instance
                        .hot_type(HotId::StopIteration)
                        .expect("StopIteration 已登记");
                    let raised = unsafe { exception.get().as_ref() }.ty();
                    if instance.is_subtype(raised, stop) {
                        // 捕获：新增一份交给续点，再 `discard` 掉本守卫那份（含 pending 槽）。
                        // SAFETY: exception 存活；这份由本驱动持有。
                        unsafe { instance.incref_object(exception.get().as_ptr()) };
                        parent_slot
                            .frame
                            .get()
                            .store_suspension_exception(instance, exception.get());
                        exception.discard();
                        let ip = parent_slot.frame.get().instruction_pointer();
                        parent_slot.decoder.set_position(ip);
                        continue;
                    }
                }
                // **A-4 P0**：挂起 opcode 的子调用抛异常 ⇒ 父帧续点作废；`memo` 引用归还，
                // 并按 `operand_slots` 弹掉操作数（模拟旧路径"先 pop 再调用"的栈形状，
                // 这样异常表的 `depth` 与改前逐字节同口径）。
                let operands = parent_slot
                    .frame
                    .get()
                    .cancel_suspension_for_raise(instance);
                for _ in 0..operands {
                    let value = parent_slot.frame.get().pop(instance)?;
                    // SAFETY: 弹下来的那份引用归本驱动归还。
                    unsafe { instance.release_object(value.as_ptr()) };
                }
            }
            let parent = stack.last_mut().expect("上一行已判空");
            match dispatch_into_frame(instance, parent, exception) {
                Ok(()) => continue,
                Err(ExecError::Raised { exception }) => {
                    pending_raise = Some(exception);
                    continue;
                }
                Err(other) => return Err(other),
            }
        }

        let event = {
            let slot = stack.last_mut().expect("栈非空");
            run_frame(instance, slot)
        };
        match event {
            Ok(FrameEvent::Return(value)) => {
                if stack.len() == 1 {
                    return Ok(ExecOutcome::Returned(value));
                }
                let mut child = stack.pop().expect("上面已判非底");
                instance.leave_call();
                // **A-2a**：委托帧要收生成器记账（置 finished／清 running／还引用）。
                let delegate_mode = child.delegate.as_ref().map(|delegate| delegate.mode);
                let resume_op = child.resume_op;
                let override_result = child.override_result.take();
                let next_default = child.next_default.take();
                let text_label = child.text_label.take();
                let native_child = child.native_child;
                child.finish_delegate(instance, true);
                // 普通同步返回：内联小整数／None／bool 直接压父栈标签，避免
                // `value_into_raw` 的单例 incref 再 `try_tag`＋release。
                let plain_return = override_result.is_none()
                    && next_default.is_none()
                    && text_label.is_none()
                    && !native_child
                    && !resume_op
                    && delegate_mode.is_none();
                if plain_return {
                    let tag = match &value {
                        Value::None => Some(crate::TaggedValue::none()),
                        Value::Bool(flag) => Some(crate::TaggedValue::bool(*flag)),
                        Value::Int(number) => crate::TaggedValue::try_small_int(*number),
                        Value::Object(_) => None,
                    };
                    if let Some(tag) = tag {
                        drop(child);
                        let parent = stack.last_mut().expect("父帧存在");
                        parent.frame.get().push_tagged(tag)?;
                        continue;
                    }
                }
                // 对象返回值可能借用子帧值栈 ⇒ 物化后再丢子帧。
                let raw = runtime::value_into_raw(instance, value);
                drop(child);
                let parent = stack.last_mut().expect("父帧存在");
                if let Some(overridden) = override_result {
                    // **A-4 P2**：`__init__` 的完成帧。返回值必须是 `None`（参照：
                    // `TypeError: __init__() should return None, not '<类型>'`），CALL 的结果是
                    // 预先建好的实例（`overridden`）。
                    let none = instance.singletons().none();
                    if raw != none {
                        let error = init_return_type_error(instance, raw);
                        // SAFETY: `raw` 是本分支交出的新引用；`overridden` 由本槽持有。
                        unsafe {
                            instance.release_object(raw.as_ptr());
                            instance.release_object(overridden.as_ptr());
                        }
                        match error {
                            ExecError::Raised { exception } => {
                                // 子帧已经弹出 ⇒ 直接把异常派发进父帧自己的异常表
                                // （与 `pending_raise` 同一口径；不能再按"栈顶帧刚抛出"处理）。
                                match dispatch_into_frame(instance, parent, exception) {
                                    Ok(()) => continue,
                                    Err(ExecError::Raised { exception }) => {
                                        pending_raise = Some(exception);
                                        continue;
                                    }
                                    Err(other) => return Err(other),
                                }
                            }
                            other => return Err(other),
                        }
                    }
                    // SAFETY: 子帧返回值 `None` 的那份引用归本驱动归还。
                    unsafe { instance.release_object(raw.as_ptr()) };
                    if let Err(error) = parent.frame.get().push(overridden) {
                        // SAFETY: push 失败 ⇒ 这份仍归本驱动归还。
                        unsafe { instance.release_object(overridden.as_ptr()) };
                        return Err(error.into());
                    }
                    continue;
                }
                // **A-4 P5a-1b**：native 多步续跑统一入口（driver 只处理 Done/Child/Handled/Error）。
                if native_child {
                    let plan = parent
                        .frame
                        .get()
                        .take_native_plan()
                        .expect("native_child 帧必须有续点");
                    match plan.resume(instance, parent, raw) {
                        crate::frame::NativeStep::Done(value) => {
                            if let Err(error) = parent.frame.get().push(value) {
                                // SAFETY: push 失败 ⇒ 这份仍归本驱动归还。
                                unsafe { instance.release_object(value.as_ptr()) };
                                return Err(error.into());
                            }
                        }
                        crate::frame::NativeStep::Child {
                            frame: next_frame,
                            override_result,
                            next_default,
                            text_label,
                        } => {
                            // SAFETY: `call_callable` 用 `mem::forget` 转移了新引用。
                            let child = Owned::new(next_frame.cast::<Frame>(), instance);
                            let mut slot = match FrameSlot::new(instance, child) {
                                Ok(slot) => slot,
                                Err(error) => {
                                    parent.frame.get().clear_native_plan(instance);
                                    if let Some(value) = override_result {
                                        // SAFETY: 这份由本分支持有。
                                        unsafe { instance.release_object(value.as_ptr()) };
                                    }
                                    if let Some(value) = next_default {
                                        // SAFETY: 同上。
                                        unsafe { instance.release_object(value.as_ptr()) };
                                    }
                                    return Err(error);
                                }
                            };
                            slot.override_result = override_result;
                            slot.next_default = next_default;
                            slot.text_label = text_label;
                            slot.native_child = true;
                            stack.push(slot);
                        }
                        crate::frame::NativeStep::Handled => {}
                        crate::frame::NativeStep::Error(ExecError::Raised { exception }) => {
                            pending_raise = Some(exception);
                        }
                        crate::frame::NativeStep::Error(other) => return Err(other),
                    }
                    continue;
                }
                // **A-4 P4**：`repr`／`str` 的文本 dunder 帧：返回值必须是 `str`。
                if let Some(protocol) = text_label {
                    // SAFETY: raw 是本分支交出的新引用。
                    let raw_ty = unsafe { raw.as_ref() }.ty();
                    // 参照：`str` **子类**实例也算合法返回值（`repr()` 原样交回该对象）。
                    if !instance.is_subtype(raw_ty, instance.singletons().str_type()) {
                        // SAFETY: 类型名由注册表持有。
                        let type_name = unsafe { raw_ty.as_ref() }.name();
                        let label = protocol.label();
                        let message = match protocol {
                            crate::frame::TextProtocol::Format => {
                                format!("__format__ must return a str, not {type_name}")
                            }
                            _ => format!("{label} returned non-string (type {type_name})"),
                        };
                        let error = instance.raise_builtin_error("TypeError", &message);
                        // SAFETY: `raw` 归本分支归还。
                        unsafe { instance.release_object(raw.as_ptr()) };
                        match error {
                            ExecError::Raised { exception } => {
                                match dispatch_into_frame(instance, parent, exception) {
                                    Ok(()) => continue,
                                    Err(ExecError::Raised { exception }) => {
                                        pending_raise = Some(exception);
                                        continue;
                                    }
                                    Err(other) => return Err(other),
                                }
                            }
                            other => return Err(other),
                        }
                    }
                    if matches!(protocol, crate::frame::TextProtocol::Ascii) {
                        let text = instance.text_value(raw).unwrap_or_default();
                        let escaped = crate::executor::protocol::escape_non_ascii(&text);
                        // SAFETY: raw 归本分支。
                        unsafe { instance.release_object(raw.as_ptr()) };
                        let escaped = instance.new_str(&escaped);
                        parent.frame.get().push(escaped)?;
                        continue;
                    }
                    // 接管语义：`Frame::push` 接手这份新引用。
                    parent.frame.get().push(raw)?;
                    continue;
                }
                // **A-4 P3c**：生成器委托帧的完成语义（`yield from`／`FOR_ITER`／`next`）。
                if let Some(mode) = delegate_mode {
                    match mode {
                        DelegateMode::Send { return_target } => {
                            if let Some(default) = next_default {
                                // SAFETY: 默认值只在 `next` 模式用；这里归本槽归还。
                                unsafe { instance.release_object(default.as_ptr()) };
                            }
                            // **接管语义**：`Frame::push` 接手 `raw`（新引用）。
                            parent.frame.get().push(raw)?;
                            parent.decoder.set_position(return_target);
                        }
                        DelegateMode::ForIter { jump_target } => {
                            if let Some(default) = next_default {
                                // SAFETY: 同上。
                                unsafe { instance.release_object(default.as_ptr()) };
                            }
                            // 生成器跑完：`for` 只要"耗尽"占位，返回值丢弃。
                            // SAFETY: `raw` 是本分支的新引用。
                            unsafe { instance.release_object(raw.as_ptr()) };
                            push(instance, parent.frame.get(), instance.singletons().null())?;
                            parent.decoder.set_position(jump_target);
                        }
                        DelegateMode::Next => {
                            if let Some(default) = next_default {
                                // `next(gen, default)`：生成器正常收尾 ⇒ 用默认值（`.value` 不用）。
                                // SAFETY: `raw` 是本分支的新引用。
                                unsafe { instance.release_object(raw.as_ptr()) };
                                if let Err(error) = parent.frame.get().push(default) {
                                    // SAFETY: push 失败 ⇒ 默认值那份归本驱动归还。
                                    unsafe { instance.release_object(default.as_ptr()) };
                                    return Err(error.into());
                                }
                            } else {
                                // `next(gen)`：`StopIteration(<返回值>)` 抛在 CALL 位置。
                                let error =
                                    crate::builtin_objects::stop_iteration(instance, Some(raw));
                                match error {
                                    ExecError::Raised { exception } => {
                                        match dispatch_into_frame(instance, parent, exception) {
                                            Ok(()) => continue,
                                            Err(ExecError::Raised { exception }) => {
                                                pending_raise = Some(exception);
                                                continue;
                                            }
                                            Err(other) => return Err(other),
                                        }
                                    }
                                    other => return Err(other),
                                }
                            }
                        }
                    }
                    continue;
                }
                if let Some(default) = next_default {
                    // `next()` 正常返回：默认值不再需要，子帧返回值即 CALL 结果。
                    // SAFETY: 这份由本槽持有。
                    unsafe { instance.release_object(default.as_ptr()) };
                }
                if resume_op {
                    // **A-4 P0**：挂起 opcode 的子调用返回 ⇒ 结果进父帧续点的 `memo`，
                    // decoder 回卷到挂起指令重放（父帧操作数仍在值栈上）。
                    let pushed = parent.frame.get().push_suspension_result(instance, raw);
                    if !pushed {
                        return Err(ExecError::Unsupported {
                            opcode: 0,
                            what: "挂起子调用返回时父帧没有续点（内核记账错）",
                        });
                    }
                    let ip = parent.frame.get().instruction_pointer();
                    parent.decoder.set_position(ip);
                    continue;
                }
                // **接管语义**（与 `CALL` 指令同款）：`raw` 是 `value_into_raw` 交出的**新引用**。
                // 非 plain 路径仍可能物化出小整数单例 ⇒ 折回标签。
                if let Some(tag) = crate::TaggedValue::try_tag_borrowed(instance, raw) {
                    // SAFETY: 标签不持有 raw 那份引用 ⇒ 归还。
                    unsafe { instance.release_object(raw.as_ptr()) };
                    parent.frame.get().push_tagged(tag)?;
                } else {
                    parent.frame.get().push(raw)?;
                }
                continue;
            }
            Ok(FrameEvent::Yield(value)) => {
                if stack.len() == 1 {
                    return Ok(ExecOutcome::Yielded(value));
                }
                // **A-2a**：委托帧让出 ⇒ 值回填父帧值栈，继续父帧（父帧下一条就是
                // `YIELD_VALUE`，会把它逐层让出去）；内层生成器保持挂起。
                let is_delegate = stack
                    .last()
                    .is_some_and(|slot| slot.delegate.is_some());
                if !is_delegate {
                    return Err(ExecError::Unsupported {
                        opcode: 0,
                        what: "显式帧栈里的内层帧让出（生成器函数在 call_callable 里已提前交出对象，不该发生）",
                    });
                }
                // `FrameEvent::Yield` 交的已经是**新引用**（`YIELD_VALUE` 刚从值栈弹出）。
                let raw = value;
                let mut child = stack.pop().expect("已判非底");
                instance.leave_call();
                // 让出只是挂起：清 running、保留生成器（不标 finished）。
                child.finish_delegate(instance, false);
                // **A-4 P3**：`next(obj, default)` 让出 ⇒ 默认值不再需要。
                if let Some(default) = child.next_default.take() {
                    // SAFETY: 这份由本槽持有。
                    unsafe { instance.release_object(default.as_ptr()) };
                }
                if let Some(overridden) = child.override_result.take() {
                    // SAFETY: 这份由本槽持有；完成帧不该让出，走到这里只做归还。
                    unsafe { instance.release_object(overridden.as_ptr()) };
                }
                drop(child);
                let parent = stack.last_mut().expect("父帧存在");
                // 接管语义：raw 是新引用，父帧下一条 `YIELD_VALUE` 会把它弹出去。
                parent.frame.get().push(raw)?;
                continue;
            }
            Err(ExecError::DeferredScriptCall {
                frame: child_frame,
                result_override,
                next_default,
                text_label,
                native_child,
            }) => {
                // SAFETY: `call_callable` 用 `mem::forget` **转移**了这份引用（新引用契约）。
                // SAFETY: `child_frame` 是 `call_callable` 用 `mem::forget` 转移过来的**新引用**。
                let child: Owned<'a, Frame> = Owned::new(child_frame.cast::<Frame>(), instance);
                let mut slot = match FrameSlot::new(instance, child) {
                    Ok(slot) => slot,
                    Err(error) => {
                        if let Some(value) = result_override {
                            // SAFETY: 这份由本变体持有，建槽失败要归还。
                            unsafe { instance.release_object(value.as_ptr()) };
                        }
                        if let Some(value) = next_default {
                            // SAFETY: 同上。
                            unsafe { instance.release_object(value.as_ptr()) };
                        }
                        return Err(error);
                    }
                };
                slot.override_result = result_override;
                slot.next_default = next_default;
                slot.text_label = text_label;
                slot.native_child = native_child;
                if let Some(function) = instance.take_pending_function() {
                    let previous = instance.current_function();
                    instance.set_current_function(Some(function));
                    slot.function_guard = Some(CurrentFunctionGuard { instance, previous });
                }
                stack.push(slot);
                continue;
            }
            Err(ExecError::DeferredGeneratorIter {
                generator,
                sent,
                jump_target,
            }) => {
                // **A-4 P3c**：`FOR_ITER` 命中生成器 ⇒ 把生成器帧作为委托帧压栈
                // （不再 `resume_generator → execute`）。`running` 已由 handler 置位；
                // `finish_delegate` 出栈时清 `running`／按需标 `finished`。
                let frame_header =
                    unsafe { (&*generator.as_ptr().cast::<GeneratorObject>()).frame() };
                // SAFETY: 帧由生成器持有，这里新增一份引用交给守卫。
                unsafe { instance.incref_object(frame_header.as_ptr()) };
                let child: Owned<'a, Frame> = Owned::new(frame_header.cast::<Frame>(), instance);
                let slot = match FrameSlot::new_delegate(
                    instance,
                    child,
                    generator,
                    sent,
                    DelegateMode::ForIter { jump_target },
                ) {
                    Ok(slot) => slot,
                    Err(error) => {
                        // `enter_call`／`running` 已由 handler 记账 ⇒ 建槽失败要还回去。
                        instance.leave_call();
                        let object =
                            unsafe { &*generator.as_ptr().cast::<GeneratorObject>() };
                        object.set_running(false);
                        // SAFETY: `new_delegate` 失败已归还 generator／sent。
                        unsafe { instance.release_object(generator.as_ptr()) };
                        return Err(error);
                    }
                };
                // **P3c**：首次恢复即"已启动"。
                // SAFETY: generator 由本槽持有，存活。
                unsafe { &*generator.as_ptr().cast::<GeneratorObject>() }.mark_started();
                stack.push(slot);
                continue;
            }
            Err(ExecError::DeferredGeneratorNext {
                generator,
                sent,
                default,
            }) => {
                let frame_header =
                    unsafe { (&*generator.as_ptr().cast::<GeneratorObject>()).frame() };
                // SAFETY: 帧由生成器持有，这里新增一份引用交给守卫。
                unsafe { instance.incref_object(frame_header.as_ptr()) };
                let child: Owned<'a, Frame> = Owned::new(frame_header.cast::<Frame>(), instance);
                let mut slot = match FrameSlot::new_delegate(
                    instance,
                    child,
                    generator,
                    sent,
                    DelegateMode::Next,
                ) {
                    Ok(slot) => slot,
                    Err(error) => {
                        instance.leave_call();
                        let object =
                            unsafe { &*generator.as_ptr().cast::<GeneratorObject>() };
                        object.set_running(false);
                        // SAFETY: `new_delegate` 失败已归还 generator／sent；default 仍归本臂。
                        if let Some(value) = default {
                            unsafe { instance.release_object(value.as_ptr()) };
                        }
                        unsafe { instance.release_object(generator.as_ptr()) };
                        return Err(error);
                    }
                };
                // **P3c**：首次恢复即"已启动"（`send` 的 just-started 判定依赖它）。
                // SAFETY: generator 由本槽持有，存活。
                unsafe { &*generator.as_ptr().cast::<GeneratorObject>() }.mark_started();
                slot.next_default = default;
                stack.push(slot);
                continue;
            }
            Err(ExecError::SuspendScriptCall { frame: child_frame }) => {
                // **A-4 P0**：父帧 opcode 挂起 ⇒ 压子帧；返回时结果进父帧续点并回卷重放。
                // SAFETY: `child_frame` 是 `call_callable` 用 `mem::forget` 转移过来的**新引用**。
                let child: Owned<'a, Frame> = Owned::new(child_frame.cast::<Frame>(), instance);
                let mut slot = FrameSlot::new(instance, child)?;
                slot.resume_op = true;
                stack.push(slot);
                continue;
            }
            Err(ExecError::DeferredGeneratorSend {
                generator,
                sent,
                return_target,
            }) => {
                // **A-2a**：`SEND` 命中生成器 ⇒ 压**委托帧**（帧已在堆上；不新开原生 `execute`）。
                // SAFETY: generator 是活着的生成器（`SEND` 里刚做的 `running` 校验）；其帧由它持有。
                let frame_header =
                    unsafe { (&*generator.as_ptr().cast::<GeneratorObject>()).frame() };
                // SAFETY: 帧由生成器持有，这里新增一份引用交给守卫。
                unsafe { instance.incref_object(frame_header.as_ptr()) };
                let child: Owned<'a, Frame> = Owned::new(frame_header.cast::<Frame>(), instance);
                let slot = match FrameSlot::new_delegate(
                    instance,
                    child,
                    generator,
                    sent,
                    DelegateMode::Send { return_target },
                ) {
                    Ok(slot) => slot,
                    Err(error) => {
                        // `SEND` 已经为本帧记过 `enter_call` ⇒ 建槽失败要还回去
                        //（`new_delegate` 自己负责归还 generator／sent 两张新引用）。
                        instance.leave_call();
                        return Err(error);
                    }
                };
                stack.push(slot);
                continue;
            }
            Err(ExecError::Raised { exception }) => {
                pending_raise = Some(exception);
                continue;
            }
            Err(other) => {
                // 机器级错误：不再逐帧派发；按 LIFO 收掉延迟帧的 `enter_call` 记账后原样上抛。
                while stack.len() > 1 {
                    let mut child = stack.pop().expect("非空");
                    instance.leave_call();
                    child.finish_delegate(instance, true);
                    let resume_op = child.resume_op;
                    if let Some(overridden) = child.override_result.take() {
                        // SAFETY: 机器错误终止 ⇒ 预建实例那份引用归还。
                        unsafe { instance.release_object(overridden.as_ptr()) };
                    }
                    drop(child);
                    if resume_op {
                        // **A-4 P0**：机器错误终止时父帧续点也要释放 `memo` 引用。
                        if let Some(parent) = stack.last() {
                            parent.frame.get().finish_suspension(instance);
                        }
                    }
                }
                return Err(other);
            }
        }
    }
}


pub mod subscript;
pub mod call;
pub mod arithmetic;
pub mod attribute;
pub mod import;
pub mod message;
pub mod values;
pub mod ctrls;
pub mod runtime;
pub mod format;
pub mod print_plan;
pub mod quickening;
pub mod iter;
pub mod iter_advance;
pub mod protocol;
pub mod step_misc;
pub mod step_checks;
pub mod step_names;
pub mod step_locals;
pub mod step_operators;
pub mod step_jumps;
pub mod step_containers;
pub mod step_iterators;
pub mod step_calls;
pub mod step_match;
pub mod step_format;
pub mod step_exceptions;
pub mod step_imports;
pub mod step_attributes;
pub mod step_generators;
