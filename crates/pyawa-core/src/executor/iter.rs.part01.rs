use crate::HotId;
use crate::builtin_objects::BoolObject;
use crate::builtin_objects::BytesObject;
use core::cell::Cell;
use crate::builtin_objects::DequeObject;
use crate::builtin_objects::DictObject;
use crate::executor::ExecError;
use crate::builtin_objects::FloatObject;
use crate::header::Header;
use crate::instance::Instance;
use crate::builtin_objects::IteratorObject;
use crate::builtin_objects::RangeObject;
use crate::builtin_objects::ListObject;
use core::ptr::NonNull;
use crate::builtin_objects::SetObject;
use crate::builtin_objects::TupleObject;
use crate::executor::arithmetic_public;
use crate::executor::call_value;
use crate::executor::is_iterator_type;
use crate::executor::iterator_type_for;
use crate::executor::raise_builtin;
use crate::executor::release;



/// **`iter(x)`**（`OM-11` 的 `iter` 槽位；公开面，`itertools.islice` 一类要用）。
///
/// 规则与 `GET_ITER` **同一处实现**：迭代器（含生成器）**原样**（新引用）；内建可迭代
/// 包一层按下标走的迭代器；其余走 `__iter__`；都没有 ⇒ 照参照**实测**的消息报
/// `TypeError: 'X' object is not iterable`。
/// 调一个**零实参**方法／可调用 ✓（`__iter__` 那一格用 ✓；`this` 是绑定 self ✓）。
fn call_callable_value(
    instance: &Instance,
    function: NonNull<Header>,
    this: Option<NonNull<Header>>,
) -> Result<NonNull<Header>, ExecError> {
    crate::executor::call::call_callable(instance, function, this, Vec::new(), Vec::new(), 0)
}

pub fn iter_value(instance: &Instance, iterable: NonNull<Header>) -> Result<NonNull<Header>, ExecError> {
    // SAFETY: iterable 由调用方保证存活。
    let ty = unsafe { iterable.as_ref() }.ty();
    // 迭代器（含生成器）就是它自己的迭代器（实测 `iter(c) is c`）
    if ty == instance.hot_type(HotId::Generator).expect("generator 已登记") || is_iterator_type(instance, ty) {
        // SAFETY: 同上。
        unsafe { instance.incref_object(iterable.as_ptr()) };
        return Ok(iterable);
    }
    // **`deque` 的迭代**（round 86，参照 `collections.deque`）：直接按 `items` 物化成一个 `list`
    // 再交给现成的 `list_iterator` ✓（**如实记**：不是参照的 `_deque_iterator`，是**快照** ✓ ——
    // 迭代中修改 deque 的语义与参照可能不同 ✗；`test_contains`／`in` 这类只读用法完全等价 ✓）。
    if instance.hot_type(HotId::Deque)
        .is_some_and(|base| instance.is_subtype(ty, base))
    {
        // SAFETY: iterable 由调用方保证存活、类型刚确认是 deque 族（载荷同构 ✓）。
        let deque = unsafe { &*iterable.as_ptr().cast::<crate::builtin_objects::DequeObject>() };
        let items: Vec<NonNull<Header>> = deque
            .items()
            .into_iter()
            .map(|item| instance.retain(item))
            .collect();
        let snapshot = instance.new_list(items);
        let iterator_type = iterator_type_for(instance, snapshot)?;
        // 迭代器要自己那份 list 引用 ✓（本函数不消耗快照 ✓）。
        // SAFETY: snapshot 是本函数的新引用，存活。
        unsafe { instance.incref_object(snapshot.as_ptr()) };
        let iterator = instance.alloc(IteratorObject::new(
            iterator_type,
            snapshot,
            Cell::new(0),
        ));
        instance.release(snapshot);
        return Ok(iterator.into_raw().cast::<Header>());
    }
    // **子类覆写 `__iter__` ⇒ 不能走内建载荷快路**（round 111）：`LyingTuple.__iter__` 只吐 `1`，
    // 但底层元组是 `(2,)` ⇒ 参照 `list(LyingTuple((2,)))` 给 `[1]` ✓；先前按类型族直造
    // `tuple_iterator` ✗ ⇒ `[2]` ✗（`seq_tests.test_constructors` ✓）。只在"没有自己的 `__iter__`"
    // 时走快路 ✓。
    let overrides_iter = {
        let ty = instance.type_of(iterable);
        instance
            .type_lookup_owner(ty, "__iter__")
            .map(|(owner, _)| {
                !instance.hot_type_is_any(
                    owner,
                    &[
                        HotId::List,
                        HotId::Tuple,
                        HotId::Dict,
                        HotId::Set,
                        HotId::FrozenSet,
                        HotId::Str,
                        HotId::Bytes,
                        HotId::ByteArray,
                        HotId::Range,
                    ],
                )
            })
            .unwrap_or(false)
    };
    if !overrides_iter {
        if let Ok(iterator_type) = iterator_type_for(instance, iterable) {
        // 迭代器对象要**自己那一份**引用（本函数不消耗入参）
        // SAFETY: iterable 由调用方保证存活。
        unsafe { instance.incref_object(iterable.as_ptr()) };
        let iterator = instance.alloc(IteratorObject::new(
            iterator_type,
            iterable,
            Cell::new(0),
        ));
        return Ok(iterator.into_raw().cast::<Header>());
        }
    }
    // **走属性通道** ✓（第 627 轮修 ✗）：`__iter__` 可能由类型的 **`getattr` 槽**动态给出 ✓（`range` 就是 ✓）
    // —— 先前只走 `attribute_optional` ✗（不查那个槽 ✓）⇒ `list(range(3))`／`for` 一类报
    // `TypeError: 'range' object is not iterable` ✗（本轮 `range_builtin` 对拍实测 ✓）。
    // **先做"不造异常"的存在性探测**（round 195）：`attribute_lookup_special` 对"没有 `__iter__`"的对象
    // 会抛一颗 AttributeError（`raise()` 给 `Err` 与 `pending` 各加一份引用），`iter_value` 这里故意吞掉它
    // ⇒ 每 `iter(旧式序列对象)` 就漏一份（并钉住回溯→帧链）。这里先**只查询**：普通对象看 MRO 的
    // `type_lookup`；有 `getattr` 槽的内建类型（`range` 一族）照旧走属性通道 ✓。没有 `__iter__` ⇒
    // 直接走旧式序列协议，**根本不会有异常诞生** ✓。
    let has_special_iter = if instance.is_type_object(iterable) {
        instance
            .type_lookup(instance.type_of(iterable), "__iter__")
            .is_some()
    } else {
        let object_type = instance.type_of(iterable);
        instance.type_lookup(object_type, "__iter__").is_some()
            || unsafe { object_type.as_ref() }.slots().getattr.is_some()
            // **`AB-73`／`AB-75`**：宿主对象的 `__iter__` 可能只经属性回退钩子给出。
            || instance.has_host_object_ops(iterable)
    };
    let special_lookup = if has_special_iter {
        crate::executor::attribute::attribute_lookup_special(instance, iterable, "__iter__")
    } else {
        // "无可查"的占位（该值只在下面 `PYAWA_ITER_ERR_DEBUG` 打印分支用到）✓。
        Err(crate::ExecError::Interrupted)
    };
    match special_lookup {
        Ok(crate::executor::Attribute::Method { function, this }) => {
            let result = call_callable_value(instance, function, Some(this))?;
            ensure_iterator_result(instance, result)
        }
        Ok(crate::executor::Attribute::Value(method))
        | Ok(crate::executor::Attribute::Owned(method)) => {
            let result = call_callable_value(instance, method, Some(iterable))?;
            ensure_iterator_result(instance, result)
        }
        Err(lookup_error) => {
            // **把探针异常按 `RaiseRef::discard` 口径还掉**（round 195 真泄漏修；阶段 2/A 起由 RAII 守卫提供）：
            // round 171/172 的三版"就地还"都因 `test_dict` 偶发失败而撤回——**本轮找到并修掉了那个
            // 真正的病根**（`mappingproxy_live` 用裸指针登记、代理地址被新 dict 复用 ⇒ 陈旧内容）。
            // 病根修掉后这里可以安全地 `exception.discard()`（release `Err` 那份 ＋ 若 `pending` 仍是它则清槽）✓。
            if let crate::ExecError::Raised { exception } = lookup_error {
                if crate::diag::flag_site!("PYAWA_ITER_ERR_DEBUG") {
                    // SAFETY: 只读计数。
                    let rc = unsafe { exception.get().as_ref() }.refcount();
                    eprintln!("[iter-err] rc={rc}");
                }
                exception.discard();
            }
            // **旧式序列协议** ✓（第 675 轮）：没有 `__iter__` 但**有 `__getitem__`** 的对象，参照按
            // `0,1,2,…` 依次取、遇 `IndexError` 收尾 ✓（`re._compiler` 的 `_compile` 迭代
            // `SubPattern` 就靠它 ✓）。这里**先物化**成列表再交给现成的 `list_iterator` ✓
            // （对 `re` 的用法等价 ✓；**如实记**：不是惰性 ✗，超大序列会先整体取完 ✓）。
            // **序列协议（`__getitem__`）⇒ 惰性迭代器**（round 85 真 bug 修 ✗）：先前这里
            // **一次物化**整个序列（循环调 `__getitem__` 到 `IndexError`）✗ ⇒ 对**无限序列**
            // （`test_iter.UnlimitedSequenceClass.__getitem__` 永不抛 IndexError）当场死循环 ✗。
            // 参照给的是**惰性**的 `iterator` 对象（每次 `__next__` 取一个下标）✓。
            // **类型对象不走序列协议**（round 153 真 bug 修 ✗）：`list(list)` 在参照里是
            // `TypeError: 'type' object is not iterable` ✓；round 152 给**注册 `list` 类型对象**加的
            // "未绑定方法描述符"让 `attribute_lookup(list, "__getitem__")` 有值 ⇒ 这里把 `list` **类型**
            // 当序列迭代 ⇒ `list.__getitem__(list, 0)` 走 native 且永不 `IndexError` ⇒ 死循环 ✗
            // （`test_iter.test_builtin_list` 首格挂住 90 s ✓）。类型对象的 `__getitem__` 只用于
            // `list.__getitem__(a, i)` 这类**显式取描述符**，不参与"可迭代"判定 ✓。
            if !instance.is_type_object(iterable)
                && crate::executor::attribute::attribute_lookup_swallowing(
                    instance,
                    iterable,
                    "__getitem__",
                )
                .is_some()
            {
                // SAFETY: iterable 由调用方保证存活；迭代器要自己那份引用。
                unsafe { instance.incref_object(iterable.as_ptr()) };
                let iterator_type = instance.hot_type(HotId::Iterator)
                    .expect("iterator 在引导期已登记");
                let object = instance.alloc(crate::builtin_objects::SequenceIteratorObject::new(
                    iterator_type,
                    iterable,
                    Cell::new(0),
                    Cell::new(false),
                ));
                return Ok(object.into_raw().cast::<Header>());
            }
            let name = instance.type_name(ty).to_owned();
            if crate::diag::flag_site!("PYAWA_ITER_DEBUG") {
                eprintln!(
                    "[iter] 不可迭代：type={name} site={}\n{}",
                    instance.current_site(),
                    std::backtrace::Backtrace::force_capture()
                );
            }
            Err(raise_builtin(
                instance,
                "TypeError",
                &format!("'{name}' object is not iterable"),
            ))
        }
    }
}

/// **`__iter__` 的返回值必须真是迭代器**（round 105）：参照的 `iter()` 会校验
/// （`TypeError: iter() returned non-iterator of type 'X'` ✓）—— 先前原样交出去 ✗ ⇒ 官方
/// `seq_tests.IterNoNext` 的 `assertRaises(TypeError, list, IterNoNext(s))` 里，
/// 失败发生在后续 `next()` ⇒ 变成**状态 5 未接线** ✗（`test_list.test_constructors` ✓）。
fn ensure_iterator_result(
    instance: &Instance,
    iterator: NonNull<Header>,
) -> Result<NonNull<Header>, ExecError> {
    let ty = unsafe { iterator.as_ref() }.ty();
    let has_next = is_iterator_type(instance, ty)
        || ty == instance.hot_type(HotId::Generator).expect("generator 已登记")
        || instance
            .type_lookup(ty, "__next__")
            .is_some();
    if has_next {
        return Ok(iterator);
    }
    let name = instance.type_name(ty);
    instance.release(iterator);
    Err(raise_builtin(
        instance,
        "TypeError",
        &format!("iter() returned non-iterator of type '{name}'"),
    ))
}

/// 判定真假——*临时*只覆盖单例表里的类型（`OM-11` 的 `__bool__` 槽位接线后改走协议）。
pub(crate) fn truthiness(instance: &Instance, raw: NonNull<Header>, _opcode: u8) -> Result<bool, ExecError> {
    // SAFETY: raw 是帧值栈上的存活对象。
    let ty = unsafe { raw.as_ref() }.ty();
    // **类型对象恒为真** ✓（参照：`bool(type)` 走 `type.__bool__` → 真；先前按"实例协议"去取
    // `__bool__` ⇒ 取到**类型字典里的原生实现**、却没有 self ⇒ `Unsupported`（`test_bool.test_types`
    // 遍历 `bool(t)` 时撞上 complex/float 一族 ✓）。
    if instance.is_type_object(raw) {
        return Ok(true);
    }
    let singletons = instance.singletons();
    if ty == singletons.none_type() {
        return Ok(false);
    }
    if ty == singletons.bool_type() {
        // SAFETY: 类型身份已确认（见本模块顶部"临时口径"）。
        return Ok(unsafe { &*raw.as_ptr().cast::<BoolObject>() }.value);
    }
    if ty == singletons.int_type() {
        // SAFETY: 同上。大整数走 `IntValue`（`int_value` 对它给 `None`，会被当成假）
        return Ok(instance.int_of(raw).map(|value| !value.is_zero()).unwrap_or(false));
    }
    // **内建容器的真假**（`OM-11` 的 `__bool__` 槽位接线前，按参照的**内建**规则 ✓）：
    // 空 `str`／`bytes`／`list`／`tuple`／`dict` ⇒ 假；`float` ⇒ `0.0`／`-0.0` 为假（`nan` 为真 ✓）。
    // 第 101 轮实测的触发器：`assert "x"`（上游 `importlib`／`site.py` 里满是这样用 ✓）。
    if instance.hot_type(HotId::Str)
        .is_some_and(|base| instance.is_subtype(ty, base))
    {
        // P3-38 S2a-2：真值按"码点/字节是否为空"（两分支一致 ✓；合法 UTF-8 结果不变 ✓）。
        return Ok(!instance.str_is_empty(raw).unwrap_or(false));
    }
    if instance.hot_type(HotId::Bytes)
        .is_some_and(|base| instance.is_subtype(ty, base))
    {
        // SAFETY: 同上。
        return Ok(!unsafe { &*raw.as_ptr().cast::<BytesObject>() }.value().is_empty());
    }
    if instance.hot_type(HotId::List)
        .is_some_and(|base| instance.is_subtype(ty, base))
    {
        // SAFETY: 同上。
        return Ok(!unsafe { &*raw.as_ptr().cast::<ListObject>() }.items().is_empty());
    }
    if instance.hot_type(HotId::Tuple)
        .is_some_and(|base| instance.is_subtype(ty, base))
    {
        // SAFETY: 同上。
        return Ok(!unsafe { &*raw.as_ptr().cast::<TupleObject>() }.items().is_empty());
    }
    if instance.hot_type(HotId::Dict)
        .is_some_and(|base| instance.is_subtype(ty, base))
    {
        // SAFETY: 同上。
        return Ok(unsafe { &*raw.as_ptr().cast::<DictObject>() }.len() != 0);
    }
    if instance.hot_type(HotId::Float)
        .is_some_and(|base| instance.is_subtype(ty, base))
    {
        // SAFETY: 同上。
        //  在 IEEE 里为**假** ⇒ 与参照一致（ 为假 ✓）；
        //  为真 ⇒  为真 ✓（与参照一致）。
        return Ok(unsafe { &*raw.as_ptr().cast::<FloatObject>() }.value() != 0.0);
    }
    // **`complex` 的真值**（task-30）：`real != 0.0 || imag != 0.0` ✓（`nan` 为真 ✓，
    // 参照实测 `bool(complex(0,0)) is False` ✓）。放在 `__bool__` 协议之前（内建规则优先 ✓）。
    if let Some((real, imag)) = instance.complex_value(raw) {
        return Ok(real != 0.0 || imag != 0.0);
    }
    // **`deque` 的真值**（真 bug 修 ✗；sys-exit 在 `unittest.mock.patch` 收尾处抓到）：非空为真 ✓
    // —— 与 `len` 同一口径 ✓。先前缺这一条 ⇒ 落到下面的"`__bool__`／`__len__` 协议"都没有 ⇒
    // **默认为真** ✗ ⇒ 空 deque 恒真 ✗ ⇒ `Lib/contextlib.py` 的 `ExitStack.__exit__`
    //（`while self._exit_callbacks: …`）死循环 ✗ ⇒ `patch().stop()` 报
    // `pop from an empty deque` ✓（实测复现：`bool(deque())` 与参照相反 ✓）。
    if instance.hot_type(HotId::Deque)
        .is_some_and(|base| instance.is_subtype(ty, base))
    {
        // SAFETY: 类型身份已确认是 deque 族。
        return Ok(unsafe { &*raw.as_ptr().cast::<DequeObject>() }.len() != 0);
    }
    // **`set` 一族**（第 103 轮）：非空为真 ✓（与 `len` 同一口径 ✓）—— 上限榜那一整族 **119** 个模块
    // 的第一句错就是 `if some_set:` ✓（`Lib/enum.py` 里满是这样用 ✓）。认**子类型** ✓。
    if ["set", "frozenset"].iter().any(|name| {
        instance
            .type_named(name)
            .is_some_and(|base| instance.is_subtype(ty, base))
    }) {
        // SAFETY: 类型身份已确认是 set 族。
        return Ok(!unsafe { &*raw.as_ptr().cast::<SetObject>() }.is_empty());
    }
    // **`__bool__`／`__len__` 协议** ✓（第 103 轮）：前五条都是**内建**规则 ✓；自定义类要走协议 ✓
    // —— 先 `__bool__` ✓（用它的返回值判真值 ✓），没有就 `__len__` ✓（非零为真 ✓），
    // 两者都没有 ⇒ **默认为真** ✓（照参照 ✓，不是报错 ✗ —— 先前这里直接 `Unsupported` ✗）。
    if let Some(method) = crate::executor::attribute_optional(instance, raw, "__bool__")? {
        // **调用抛错时 `method` 这份新引用也要还**（task-18：`?` 直接上抛会漏一个绑定方法对象
        // ⇒ 它持有 `self` ⇒ 每失败一次漏 2 个对象；实测 `bool(BadBool())` ×5000 漏 10000）。
        let result = match call_value(instance, method, &[], &[]) {
            Ok(result) => result,
            Err(error) => {
                release(instance, method);
                return Err(error);
            }
        };
        release(instance, method);
        // **`__bool__` 必须返回 `bool`** ✓（参照实测：`self`／`"Yes"`／`1` 都报 `TypeError`，
        // 文案 `__bool__ should return bool, returned <类型名>`）。先前对返回值**再取一次真值** ✗
        // ⇒ `__bool__` 返回 `self` 时**无限递归** ⇒ Rust 栈溢出 abort ✗（`test_bool` 实测 ✓）。
        let result_type = unsafe { result.as_ref() }.ty();
        if result_type == instance.singletons().bool_type() {
            // SAFETY: 类型身份已确认。
            let truth = unsafe { &*result.as_ptr().cast::<crate::builtin_objects::BoolObject>() }.value;
            release(instance, result);
            return Ok(truth);
        }
        let type_name = instance.type_name(result_type).to_owned();
        release(instance, result);
        return Err(raise_builtin(
            instance,
            "TypeError",
            &format!("__bool__ should return bool, returned {type_name}"),
        ));
    }
    if let Some(method) = crate::executor::attribute_optional(instance, raw, "__len__")? {
        // 同 `__bool__`：调用抛错时 `method` 也要还（否则漏绑定方法 ＋ self）。
        let result = match call_value(instance, method, &[], &[]) {
            Ok(result) => result,
            Err(error) => {
                release(instance, method);
                return Err(error);
            }
        };
        release(instance, method);
        // **`__len__` 的返回值**：整数（含大整数 ⇒ `OverflowError`）且 `>= 0`（否则 `ValueError`）✓
        // —— 参照实测：`-1` ⇒ `ValueError: __len__() should return >= 0`；`"x"` ⇒
        // `TypeError: 'str' object cannot be interpreted as an integer` ✓。
        let Some(number) = instance.int_of(result) else {
            let type_name = instance.type_name(unsafe { result.as_ref() }.ty()).to_owned();
            release(instance, result);
            return Err(raise_builtin(
                instance,
                "TypeError",
                &format!("'{type_name}' object cannot be interpreted as an integer"),
            ));
        };
        let Some(length) = number.to_i64() else {
            release(instance, result);
            return Err(raise_builtin(
                instance,
                "OverflowError",
                "cannot fit 'int' into an index-sized integer",
            ));
        };
        release(instance, result);
        if length < 0 {
            return Err(raise_builtin(
                instance,
                "ValueError",
                "__len__() should return >= 0",
            ));
        }
        return Ok(length != 0);
    }
    Ok(true)
}

/// **被迭代源类型 → 布局种类**（round 146 性能）：`iterable_length`／`iterable_item` 先前对
/// 每个元素都做 7 次 `type_is_subtype_of`（每次 `type_named` ＋ MRO 线性扫 ✗）；这里按**类型地址**
/// 缓存一次判定（`thread_local`，类型布局与判定结果与实例无关 ✓），之后每元素只付一次哈希 ✓。
const SOURCE_TUPLE: u8 = 1;
const SOURCE_LIST: u8 = 2;
const SOURCE_DICT: u8 = 3;
const SOURCE_SET: u8 = 4;
const SOURCE_STR: u8 = 5;
const SOURCE_BYTES: u8 = 6;
const SOURCE_BYTEARRAY: u8 = 7;
const SOURCE_UNKNOWN: u8 = 0;

fn source_kind(instance: &Instance, ty: NonNull<crate::TypeObject>) -> u8 {
    if let Some(kind) = instance.iterable_source_kind(ty) {
        return kind;
    }
    let kind = if type_is_subtype_of(instance, ty, "tuple") {
        SOURCE_TUPLE
    } else if type_is_subtype_of(instance, ty, "list") {
        SOURCE_LIST
    } else if type_is_subtype_of(instance, ty, "dict") {
        SOURCE_DICT
    } else if type_is_subtype_of(instance, ty, "set") || type_is_subtype_of(instance, ty, "frozenset") {
        SOURCE_SET
    } else if type_is_subtype_of(instance, ty, "str") {
        SOURCE_STR
    } else if type_is_subtype_of(instance, ty, "bytes") {
        SOURCE_BYTES
    } else if type_is_subtype_of(instance, ty, "bytearray") {
        SOURCE_BYTEARRAY
    } else {
        SOURCE_UNKNOWN
    };
    instance.set_iterable_source_kind(ty, kind);
    kind
}

/// 该类型是不是内建 `name`（**含子类** ✓）。
///
/// **task-14 真 bug 修** ✗：先前 `iterable_length`／`iterable_item` 对 tuple／list／set／str／bytes
/// 按**恰好**是那个内建类型判 ✗ ⇒ **子类**（`namedtuple` 的实例 ✓）报"只接线了…的内建迭代器" ✓
/// ⇒ `list(Point(1,2))`／`_asdict()` 全废 ✓。载荷同构 ⇒ 照用 ✓（与 `dict` 那条同一把尺子 ✓）。
fn type_is_subtype_of(
    instance: &Instance,
    ty: NonNull<crate::TypeObject>,
    name: &str,
) -> bool {
    instance
        .type_named(name)
        .is_some_and(|base| instance.is_subtype(ty, base))
}

/// 被迭代对象的元素个数。
pub(crate) fn iterable_length(
    instance: &Instance,
    raw: NonNull<Header>,
    opcode: u8,
) -> Result<usize, ExecError> {
    // SAFETY: raw 是存活对象。
    let ty = unsafe { raw.as_ref() }.ty();
    let kind = source_kind(instance, ty);
    if kind == SOURCE_TUPLE {
        // SAFETY: 类型身份已确认。
        return Ok(unsafe { &*raw.as_ptr().cast::<TupleObject>() }.len());
    }
    if kind == SOURCE_LIST {
        // SAFETY: 同上。
        return Ok(unsafe { &*raw.as_ptr().cast::<ListObject>() }.len());
    }
    if kind == SOURCE_DICT {
        // SAFETY: 同上。
        return Ok(unsafe { &*raw.as_ptr().cast::<DictObject>() }.len());
    }
    if kind == SOURCE_SET {
        // **`frozenset` 与 `set` 同一份载荷**（第 292 轮）：`UNPACK_SEQUENCE` 一族按元素个数
        // 走这条路 ✓ ⇒ 先前只认 `set` ✗ ⇒ `'frozenset' object is not iterable` 之后又撞一条 ✗。
        // SAFETY: 同上。
        return Ok(unsafe { &*raw.as_ptr().cast::<SetObject>() }.len());
    }
    if kind == SOURCE_STR {
        // P3-38 S2a-2：`len(str)` 按**码点计数**（代理各算 1 ✓；合法 UTF-8 与旧口径一致 ✓）。
        if let Some(length) = instance.str_code_point_len(raw) {
            return Ok(length);
        }
    }
    if kind == SOURCE_BYTES {
        // SAFETY: 同上。
        return Ok(unsafe { &*raw.as_ptr().cast::<BytesObject>() }.value().len());
    }
    if kind == SOURCE_BYTEARRAY {
        // **`bytearray` 也要认** ✓（第 645 轮）：载荷是 `BytearrayObject` ✓（`bytes` 那条对不上 ✗）
        // ⇒ `list(bytearray(…))` 先前报"只接线了 tuple／list／dict／set／str／bytes 的内建迭代器" ✗。
        // SAFETY: 类型身份已确认。
        return Ok(unsafe { &*raw.as_ptr().cast::<crate::builtin_objects::BytearrayObject>() }
            .value()
            .len());
    }
    Err(ExecError::Unsupported {
        opcode,
        what: Box::leak(
            format!(
                "'{}'：只接线了 tuple／list／dict／set／str／bytes 的内建迭代器（其余走 __iter__ 协议）",
                instance.type_name(ty)
            )
            .into_boxed_str(),
        ),
    })
}

/// 取被迭代对象的第 `index` 个元素（**新引用**；`str` 会造一个单字符 `str`）。
pub(crate) fn iterable_item(
    instance: &Instance,
    raw: NonNull<Header>,
    index: usize,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    // SAFETY: raw 是存活对象。
    let ty = unsafe { raw.as_ref() }.ty();
    let kind = source_kind(instance, ty);

    let owned = |value: NonNull<Header>| {
        // SAFETY: value 由容器持有，存活。
        unsafe { instance.incref_object(value.as_ptr()) };
        value
    };

    if kind == SOURCE_TUPLE {
        // SAFETY: 类型身份已确认。
        let value = unsafe { &*raw.as_ptr().cast::<TupleObject>() }.item(index);
        return value.map(owned).ok_or(ExecError::Unsupported {
            opcode,
            what: "迭代器游标越界",
        });
    }
    if kind == SOURCE_LIST {
        // SAFETY: 同上。
        let value = unsafe { &*raw.as_ptr().cast::<ListObject>() }.item(index);
        return value.map(owned).ok_or(ExecError::Unsupported {
            opcode,
            what: "迭代器游标越界",
        });
    }
    if kind == SOURCE_DICT {
        // SAFETY: 同上。字典迭代的是**键**（与参照实现一致）
        let value = unsafe { &*raw.as_ptr().cast::<DictObject>() }
            .entry(index)
            .map(|(key, _)| key);
        return value.map(owned).ok_or(ExecError::Unsupported {
            opcode,
            what: "迭代器游标越界",
        });
    }
    if kind == SOURCE_SET {
        // **`frozenset` 与 `set` 同一份载荷**（第 292 轮）：按游标取元素这条路也要认它 ✓
        //（`_collections_abc` 注册基类时迭代集合 ✓，元类路径打通后当场踩到 ✓）。
        // SAFETY: 同上。
        let value = unsafe { &*raw.as_ptr().cast::<SetObject>() }.item(index);
        return value.map(owned).ok_or(ExecError::Unsupported {
            opcode,
            what: "迭代器游标越界",
        });
    }
    if kind == SOURCE_STR {
        // P3-38 S2a-2 批 2：按**码点**取第 `index` 个（孤立代理也各占一格 ✓），单字符对象走
        // `new_str_code_point`（标量⇒UTF-8 表示；代理⇒WTF-8 表示 ✓）。
        let point = instance
            .str_code_point_at(raw, index)
            .ok_or(ExecError::Unsupported {
                opcode,
                what: "迭代器游标越界",
            })?;
        return Ok(instance.new_str_code_point(point));
    }
    // `bytes`：迭代给**整数**（实测 `list(b'ab') == [97, 98]`）
    if kind == SOURCE_BYTES {
        // SAFETY: 同上。
        let value = unsafe { &*raw.as_ptr().cast::<BytesObject>() }.value().to_vec();
        let byte = *value.get(index).ok_or(ExecError::Unsupported {
            opcode,
            what: "迭代器游标越界",
        })?;
        return Ok(instance.new_int(i64::from(byte)));
    }
    // **`bytearray`：与 `bytes` 同款，按整数给** ✓（第 647 轮 ✗ 修）：载荷是 `BytearrayObject` ✓
    // —— 先前这条 `iterable_item` 只认 `bytes` ✗ ⇒ `list(bytearray(…))` 报"只接线了 tuple／list／dict／
    // set／str／bytes 的迭代" ✗（**源码里那句本身就是短的** ✗，所以前几轮加的类型名永远显不出来 ✓）。
    if kind == SOURCE_BYTEARRAY {
        // SAFETY: 类型身份已确认。
        let value = unsafe { &*raw.as_ptr().cast::<crate::builtin_objects::BytearrayObject>() }
            .value()
            .clone();
        let byte = *value.get(index).ok_or(ExecError::Unsupported {
            opcode,
            what: "迭代器游标越界",
        })?;
        return Ok(instance.new_int(i64::from(byte)));
    }
    Err(ExecError::Unsupported {
        opcode,
        what: Box::leak(
            format!(
                "'{}'：只接线了 tuple／list／dict／set／str／bytes／bytearray 的迭代",
                instance.type_name(ty)
            )
            .into_boxed_str(),
        ),
    })
}

