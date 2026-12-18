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
pub(crate) enum Step<'a> {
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

