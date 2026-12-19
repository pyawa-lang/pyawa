// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`CONTAINS_OP`**（`in`／`not in`）的判定：`str`／`list`／`tuple`／`dict`／`set`。
///
/// 实测的两条错误消息（**禁止**近似）：
/// - 容器不是那几类 ⇒ `argument of type 'X' is not a container or iterable`
/// - 容器是 `str` 而左操作数不是 `str` ⇒ `'in <string>' requires string as left operand, not X`
///
/// 元素比较走 [`values_equal`]（本层口径：整数／浮点／字符串按值，其余**按身份**）。
/// 所以容器之间的值相等（`[] in [[], []]`、`1 == [1]`）**尚未**接通——那是
/// `OM-11` 的 `richcompare` 槽位那一摊（`lib.rs` 的清单里记着），不是 `in` 自己的事。
pub(crate) fn contains(
    instance: &Instance,
    container: NonNull<Header>,
    item: NonNull<Header>,
    opcode: u8,
) -> Result<bool, ExecError> {
    // SAFETY: container 是帧值栈上的存活对象。
    let container_type = unsafe { container.as_ref() }.ty();
    if container_type == instance.singletons().str_type() {
        // P3-38 S2a-2 批 2：`in` 改**安全口径**——两边都是 str 时按 WTF-8 字节子串判 ✓
        //（自同步编码 ⇒ 等价码点子序列 ✓，见 `Instance::str_contains` 的注释）。
        if let Some(found) = instance.str_contains(container, item) {
            return Ok(found);
        }
        // 左操作数不是 str ⇒ 参照的 TypeError 文案 ✓
        // SAFETY: item 是存活对象。
        let item_type = unsafe { item.as_ref() }.ty();
        // SAFETY: 类型名由注册表持有。
        let name = unsafe { item_type.as_ref() }.name();
        return Err(raise_builtin(
            instance,
            "TypeError",
            &format!("'in <string>' requires string as left operand, not {name}"),
        ));
    }
    // **`range` 的成员判定** ✓（round 56）：参照的 `in range(...)` 是**算术**判定，不是容器迭代
    // —— `1.0 in range(3)` ⇒ True、`'a' in range(3)` ⇒ False、`range(3) in range(3)` ⇒ False ✓。
    // 先前没有这一档 ✗ ⇒ 落进"不是容器"的 TypeError ✗（`test_genexps` 的
    // `... if j in range(n)` ✓）。
    if Some(container_type) == instance.hot_type(HotId::Range) {
        // SAFETY: 类型身份已确认，载荷布局是 `RangeObject`。
        let range = unsafe { &*container.as_ptr().cast::<RangeObject>() };
        // 只认整数（含 `bool`／`int` 子类）与**整值浮点**（参照对 `1.0` 也判 True ✓）。
        let value: Option<i64> = instance.int_value(item).or_else(|| {
            instance.float_value(item).and_then(|number| {
                let min = i64::MIN as f64;
                let max = i64::MAX as f64;
                if number.is_finite() && number.fract() == 0.0 && number >= min && number <= max {
                    Some(number as i64)
                } else {
                    None
                }
            })
        });
        let Some(value) = value else {
            return Ok(false);
        };
        let (start, stop, step) = (range.start(), range.stop(), range.step());
        let contained = if step > 0 {
            value >= start && value < stop && (value - start) % step == 0
        } else {
            value <= start && value > stop && (start - value) % (-step) == 0
        };
        return Ok(contained);
    }
    // `bytes`：**子串**查找（实测 `b'ab' in b'abc'`）；左操作数不是 bytes 时报实测的消息。
    // **整数那一档**（第 284 轮按参照实测补 ✓）：`98 in b"b"` ⇒ `True` ✓、
    // `300 in b"ab"`／`(-1) in b"ab"` ⇒ `ValueError: byte must be in range(0, 256)` ✓、
    // `"a" in b"ab"` ⇒ `TypeError: a bytes-like object is required, not 'str'` ✓
    //（`Lib/` 里 `codecs`／`base64_codec` 一族真的会 `b in bytes` 判字节 ✓）。
    if Some(container_type) == instance.hot_type(HotId::Bytes) {
        let value = instance.bytes_value(container).unwrap_or_default().to_vec();
        // **认 `int` 及其子类** ✓（第 681 轮真 bug 修 ✗）：先前用 `type_of(item) == int` ✗ ⇒
        // `re._constants` 的 `_NamedIntConstant`（**`int` 的子类** ✓）落不进这一档 ✓ ⇒ 明明给的是整数，
        // 却报 `TypeError: a bytes-like object is required, not 'int'` ✗（`_optimize_charset` 里
        // `x in b"…"` 一族当场踩到 ✓；`bool` 也是 `int` 的子类 ✓，参照口径一致 ✓）。
        if instance.hot_type(HotId::Int)
            .is_some_and(|int_type| instance.is_subtype(instance.type_of(item), int_type))
        {
            // 超出 `i64` 的整数一定不在 0..256 ✓（参照给的是同一条 `ValueError` ✓）
            let byte = instance.int_value(item).unwrap_or(-1);
            if !(0..256).contains(&byte) {
                return Err(raise_builtin(
                    instance,
                    "ValueError",
                    "byte must be in range(0, 256)",
                ));
            }
            return Ok(value.contains(&(byte as u8)));
        }
        let Some(needle) = instance.bytes_value(item).map(<[u8]>::to_vec) else {
            let name = instance.type_name(instance.type_of(item));
            return Err(raise_builtin(
                instance,
                "TypeError",
                &{
                    if crate::diag::flag_site!("PYAWA_BYTESLIKE_DEBUG") {
                        eprintln!(
                            "[byteslike] 类型={name} 站点={}",
                            instance.current_site()
                        );
                    }
                    format!("a bytes-like object is required, not '{name}'")
                },
            ));
        };
        if needle.is_empty() {
            return Ok(true);
        }
        return Ok(value.windows(needle.len()).any(|window| window == needle.as_slice()));
    }
    if instance.is_subtype(container_type, instance.hot_type(HotId::List).expect("list 已登记")) {
        // **富比较协议**（round 110）：`in` 对序列必须逐项走 `==`（含用户 `__eq__`／反射／
        // `NotImplemented` 回退 ✓，并按**顺序**短路 ✓，异常原样传播 ✓）—— 先前用只认内建值的
        // `values_equal` ✗ ⇒ `ALWAYS_EQ in [1]` 判 False ✗、`StopCompares` 的异常被吞 ✗
        //（官方 `seq_tests.test_contains_fake`／`test_contains_order` ✓）。比较次序照参照
        // `PyObject_RichCompareBool(item, el, Py_EQ)` ⇒ **查找值在左** ✓。
        // SAFETY: 类型身份已确认。
        let object = unsafe { &*container.as_ptr().cast::<ListObject>() };
        // **长度每轮重读**（round 110 真 bug 修 ✗）：`__eq__` 可能把被查列表改小
        //（`list_tests.test_contains_fake` 的 `EvilCmp`／`test_equal_operator_modifying_operand` ✓）；
        // 参照 `list_contains` 也是每轮 `PyList_GET_SIZE(a)` ✓ —— 先前先取 `0..len` 再逐项下标 ✗
        // ⇒ 缩表后 `item()` 越界 panic ✗。
        let mut index = 0usize;
        while index < object.len() {
            let element = object.item(index).expect("刚查过长度，下标在范围内");
            // **比较期间自己持一份**（round 110 真 bug 修 ✗）：`__eq__` 可能把列表清空／改小
            // ⇒ 借用视图立刻悬垂 ✗（先前直接比较 ⇒ `test_list` 段错误 ✗；参照 `list_contains`
            // 先 `Py_INCREF` 再比 ✓）。
            unsafe { instance.incref_object(element.as_ptr()) };
            let verdict = crate::executor::protocol::equality_public(instance, element, item);
            unsafe { instance.release_object(element.as_ptr()) };
            if verdict? {
                return Ok(true);
            }
            index += 1;
        }
        return Ok(false);
    }
    if instance.is_subtype(container_type, instance.hot_type(HotId::Tuple).expect("tuple 已登记")) {
        // SAFETY: 同上。
        let object = unsafe { &*container.as_ptr().cast::<TupleObject>() };
        for index in 0..object.len() {
            let element = object.item(index).expect("下标在范围内");
            if crate::executor::protocol::equality_public(instance, item, element)? {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    // **`dict` 子类若覆写 `__contains__`，必须走协议**（round 212 真 bug 修 ✗）：
    // `class lowerdict(dict): def __contains__(self, k): …`（`test_collections.TestChainMap.test_new_child`）
    // 先前一律走"哈希查键"快路 ☒ ⇒ 覆写被跳过 ⇒ `'B' in d` 判 False ⇒ `d.get('B',100)` 给 100 ✗。
    // 判据：`container_type` 的 `__contains__` 与 `dict` 那份**同一可调用**才走快路 ✓。
    let dict_contains_override = instance.is_subtype(container_type, instance.hot_type(HotId::Dict).expect("dict 已登记"))
        && instance.type_lookup(container_type, "__contains__")
            != instance.type_lookup(instance.hot_type(HotId::Dict).expect("dict 已登记"), "__contains__");
    if instance.is_subtype(container_type, instance.hot_type(HotId::Dict).expect("dict 已登记")) && !dict_contains_override {
        // 不可哈希的项 ⇒ 参照的 TypeError ✓（task-46；`[1] in d` ⇒
        // `cannot use 'list' as a dict key (unhashable type: 'list')` ✓）。
        crate::builtin::dict::reject_unhashable_key(instance, item)?;
        // **哈希索引 ＋ `==` 语义**（round 116）：先前逐项"结构相等" ✗ ⇒ 用户键（覆写
        // `__hash__`／`__eq__`）查不到 ✗，且大表 O(n)。`dict_lookup_key` 已含不可哈希线性兜底 ✓。
        return Ok(instance.dict_lookup_key_checked(container, item)?.is_some());
    }
    // **`set` 有自己的一份**（第 236 轮修 SIGSEGV）：此前这一支和 `dict` 合在一起、把 set 强转成
    // `DictObject` 再遍历 `entries()` ⇒ **类型混淆**、读越界直接崩（推导式能造集合后才被触发）
    // **`frozenset` 与 `set` 同一份载荷** ✓（第 236 轮 ✓）⇒ `in` 也要一并认 ✓
    //（第 283 轮修 ✗：先前只认 `set` ✗ ⇒ `1 in frozenset([1, 2])` 报
    //  `TypeError: argument of type 'frozenset' is not a container or iterable` ✗ ——
    //  `collections` 那一族 **12** 个模块压在它上面 ✓）。
    if instance.is_subtype(container_type, instance.hot_type(HotId::Set).expect("set 已登记"))
        || Some(container_type) == instance.hot_type(HotId::FrozenSet)
    {
        // **哈希索引**（round 70）：先前逐元素线性扫 ⇒ `name in seen` 在 8000 项集合上
        // 2.5 s ⇒ O(n²) ✗（`test_collections.test_large_size` 因此超时）；走
        // `set_contains`（惰性哈希索引 ✓，不可哈希退回线性 ✓）。
        return Ok(crate::builtin::set::set_contains(instance, container, item)?.is_some());
    }
    // **协议回退**（第 514 轮真 bug 修 ✗）：类型自带 `__contains__` ⇒ 调它 ✓
    // （参照口径：`in` **先**走 `__contains__` ✓、再走 `__iter__` ✓）。
    // 实测：`'X' in os.environ`（`os._Environ`，`collections.abc.MutableMapping` 的子类 ✓）先前直接报
    // `argument of type '_Environ' is not a container or iterable` ✗ ⇒ 这一条压着
    // `xml.sax`（5 个 ✓）＋ `xml.dom.pulldom` ✓（`tools/next_work.py` 的队列 ✓）。
    // **`AB-73`/`AB-75`**：宿主对象没有类型字典条目，但 `getattr_fn` 可能就是唯一实现 ⇒
    // 在"类型自带 `__contains__`"与迭代回退之前，先走统一属性通道问一次。
    if instance.has_host_object_ops(container) {
        if let Some(returned) = crate::executor::protocol::call_protocol_method(
            instance,
            container,
            "__contains__",
            &[item],
        )? {
            let truth = crate::executor::truthiness(instance, returned, opcode)?;
            crate::executor::release(instance, returned);
            return Ok(truth);
        }
    }
    if let Some(found) = instance.type_lookup(container_type, "__contains__") {
        // **`__contains__ = None` 会阻断迭代回退** ✓（参照口径；`test_contains.test_block_fallback`
        // 钉住）：此时报"不是容器"的 TypeError ✓，**不**再按 `__iter__` 回退 ✓。
        if found == instance.singletons().none() {
            // SAFETY: container 是存活对象。
            let name = unsafe { container_type.as_ref() }.name();
            return Err(raise_builtin(
                instance,
                "TypeError",
                &format!("argument of type '{name}' is not a container or iterable"),
            ));
        }
        // 实参按"借用视图"交给 `call_callable`（它自己会 retain ✓）。`bound=Some(container)` 已把
        // `self` 补进实参表 ✗ ⇒ 这里**只**交 `item`（先前多交一个 `container` ⇒ 实测
        // `TypeError: __contains__() takes 2 positional arguments but 3 were given` ✗）。
        instance.retain(item);
        let returned = crate::executor::call::call_callable(
            instance,
            found,
            Some(container),
            vec![item],
            Vec::new(),
            opcode,
        )?;
        let truth = crate::executor::truthiness(instance, returned, opcode)?;
        crate::executor::release(instance, returned);
        return Ok(truth);
    }
    // **迭代回退**（round 86，参照 `in` 的第二条通道）：没有 `__contains__` 的对象按 `__iter__`／
    // 旧式 `__getitem__`／内建可迭代（`deque` 等）逐个比较 ✓（`test_contains` 的 `seq`／`deque` 钉住）。
    // 拿不到迭代器（既不是容器也不能迭代）⇒ 仍报原来那句 TypeError ✓。
    let iterator = match iter_value(instance, container) {
        Ok(iterator) => Some(iterator),
        Err(crate::ExecError::Raised { exception }) => {
            // **用户 `__iter__`／`__getitem__` 抛的异常要原样上抛** ✓（round 184 真 bug 修 ✗）：
            // 参照里 `3 in BadIterableClass()`（`__iter__` 抛 `ZeroDivisionError`）给的是
            // **那个异常**，不是"不是容器"的 TypeError ✗（`test_iter.test_in_and_not_in` ✓）。
            // 只有**`TypeError`**（"不可迭代"那一档）才吞掉、落到本函数末尾统一报 ✓。
            // SAFETY: exception 是存活对象。
            let raised = unsafe { exception.get().as_ref() }.ty();
            let type_error = instance.hot_type(HotId::TypeError)
                .expect("TypeError 在引导期已登记");
            if instance.is_subtype(raised, type_error) {
                exception.discard();
                None
            } else {
                return Err(crate::ExecError::Raised { exception });
            }
        }
        Err(other) => return Err(other),
    };
    if let Some(iterator) = iterator {
        let mut found = false;
        loop {
            match crate::executor::advance_iterator(instance, iterator, opcode) {
                Ok(Some(value)) => {
                    // **富比较协议**（round 184 真 bug 修 ✗）：`in` 的**迭代回退**也要走 `==`
                    // （含用户 `__eq__`／**反射**／`NotImplemented` 回退／异常传播 ✓）——
                    // 先前用只认内建值的 `values_equal` ✗ ⇒ `ALWAYS_EQ in IteratorProxyClass(iter([1]))`
                    // 判 False ✗（`test_iter.test_in_and_not_in` ✓）。比较次序照参照
                    // **容器元素在左、查找值在右**（与参照 `PyObject_RichCompareBool(el, item)` 同口径 ✓：
                    // `1 == ALWAYS_EQ` 走反射 ✓；`NEVER_EQ == ALWAYS_EQ` 左值给出 `False` ⇒ 不再反射 ✓）。
                    let verdict = crate::executor::protocol::equality_public(instance, value, item);
                    crate::executor::release(instance, value);
                    if verdict? {
                        found = true;
                        break;
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    crate::executor::release(instance, iterator);
                    return Err(error);
                }
            }
        }
        crate::executor::release(instance, iterator);
        return Ok(found);
    }
    // SAFETY: container 是存活对象。
    let _ = opcode;
    let name = unsafe { container_type.as_ref() }.name();
    Err(raise_builtin(
        instance,
        "TypeError",
        &format!("argument of type '{name}' is not a container or iterable"),
    ))
}

/// 把 Rust 的 `1.234568e4` 归一成 C 的 `1.234568e+04` ✓（指数至少两位、带符号 ✓）。
pub(crate) fn normalize_exponent(text: &str, upper: bool) -> String {
    let Some((mantissa, exponent)) = text.split_once(['e', 'E']) else {
        return text.to_owned();
    };
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let marker = if upper { 'E' } else { 'e' };
    format!("{mantissa}{marker}{}{:02}", if exponent < 0 { '-' } else { '+' }, exponent.abs())
}

/// 去掉 `%g` 结果末尾多余的零与孤立的小数点 ✓。
pub(crate) fn strip_trailing_zeros(text: &str) -> String {
    let Some((mantissa, exponent)) = text.split_once(['e', 'E']) else {
        if text.contains('.') {
            return text.trim_end_matches('0').trim_end_matches('.').to_owned();
        }
        return text.to_owned();
    };
    let trimmed = if mantissa.contains('.') {
        mantissa.trim_end_matches('0').trim_end_matches('.')
    } else {
        mantissa
    };
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if exponent == 0 {
        trimmed.to_owned()
    } else {
        format!("{trimmed}e{}{:02}", if exponent < 0 { '-' } else { '+' }, exponent.abs())
    }
}

/// **序列拼接／`+` 的公开入口**（`operator.concat` 与 `operator.add` 共用；将来 `BINARY_OP` 的 `+` 也用它）。
/// 实测：`concat(['a'], ['b'])` 与 `add(['a'], ['b'])` **都是**拼接 ⇒ 两者同一条路。
/// 支持 `str`／`list`／`tuple` 拼接；其余（含整数）落到 [`arithmetic_public`] 的 `+`
/// （整数相加、非可比报实测消息）。
pub fn concat_public(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    // SAFETY: 两个都是存活对象（调用方保证）。
    let (left_type, right_type) = unsafe { (left.as_ref().ty(), right.as_ref().ty()) };
    // **`str + str`**（P3-38 S2a-2 批 2）：在 **WTF-8 字节层**拼接 ✓（合法 UTF-8 的拼接字节与旧口径
    // 完全一致；含孤立代理的串也能拼 ✓）。结果走 `new_str_wtf8` ⇒ 合法 UTF-8 结果仍存 Utf8 ✓。
    if instance.is_str_object(left) && instance.is_str_object(right) {
        let mut joined = instance
            .str_wtf8_bytes(left)
            .expect("刚判过是 str")
            .to_vec();
        joined.extend_from_slice(instance.str_wtf8_bytes(right).expect("刚判过是 str"));
        return Ok(instance
            .new_str_wtf8(&joined)
            .expect("两个合法 WTF-8 的拼接仍合法"));
    }
    // **`bytearray` 拼接** ✓（第 643 轮）：任一操作数是 `bytearray` ⇒ 结果给 **`bytearray`** ✓（参照口径 ✓）；
    // 另一侧要是 `bytes`／`bytearray` ✓。`re._compiler` 的 `data += chunk` 正需要它 ✓
    //（先前报 `unsupported operand type(s) for +: 'bytearray' and 'bytes'` ✗）。
    // **round 248 性能（A2-3）**：这里先前的 `type_name(...)` 比较会**每次二元运算分配两个
    // `String`** ✗（`+=` 的公共税；perf 里 `Vec<u8> from_iter` ≈3% 就是它）⇒ 改**类型指针比较** ✓。
    // 口径与原实现一致：按**精确类型**认（`bytes`／`bytearray`／`memoryview`）。
    let is_byte_like = |ty: NonNull<crate::TypeObject>| {
        [HotId::Bytes, HotId::ByteArray, HotId::MemoryView]
            .iter()
            .any(|id| instance.hot_type_is(*id, ty))
    };
    if (instance.hot_type_is(HotId::ByteArray, left_type)
        || instance.hot_type_is(HotId::ByteArray, right_type))
        && is_byte_like(left_type)
        && is_byte_like(right_type)
    {
        let mut joined: Vec<u8> = Vec::new();
        for side in [left, right] {
            let side_type = instance.type_of(side);
            if instance.hot_type_is(HotId::ByteArray, side_type) {
                // SAFETY: 类型身份已确认，载荷就是 `BytearrayObject`。
                let data = unsafe { &*side.as_ptr().cast::<crate::builtin_objects::BytearrayObject>() };
                joined.extend(data.value().iter().copied());
            } else if instance.hot_type_is(HotId::MemoryView, side_type) {
                // **`bytearray += memoryview`**（round 91，性能修 ✗）：`Lib/_pyio.py` 的
                // `BufferedWriter.write` 是 `self._write_buf += memoryview(b)` ✓ —— 先前这一档
                // 落进通用迭代（逐个元素走 Python 协议）⇒ 100 KB 要 0.27 s ✗（`test_bufio`
                // 因此 >200 s、超出调查器 120 s 超时 ✓）。这里按 `tobytes` 同一口径**整段拷贝** ✓。
                if let Some((source, _format, _itemsize, offset, nbytes)) =
                    crate::builtin_objects::memoryview_fields(instance, side)
                {
                    if let Some(bytes) = crate::builtin_objects::memoryview_source_bytes(instance, source) {
                        let end = (offset + nbytes).min(bytes.len());
                        joined.extend_from_slice(&bytes[offset.min(end)..end]);
                    }
                }
            } else {
                // SAFETY: 同上（另一侧是 `bytes`）。
                let data = unsafe { &*side.as_ptr().cast::<crate::builtin_objects::BytesObject>() };
                joined.extend(data.value().iter().copied());
            }
        }
        let ty = instance.hot_type(HotId::ByteArray)
            .expect("引导期已登记 bytearray 类型");
        return Ok(instance
            .alloc(crate::builtin_objects::BytearrayObject::new(
                ty,
                std::cell::RefCell::new(joined),
            ))
            .into_raw()
            .cast::<Header>());
    }
    // `bytes + bytes`（`P1-12`；实测 `b'ab' + b'cd' == b'abcd'`）
    // **`bytes` 子类**也收（`bytearray` 已在上一支处理 ✓）：载荷视图统一走 `bytes_like_value` ✓。
    let (left_bytes, right_bytes) = (
        instance.bytes_like_value(left),
        instance.bytes_like_value(right),
    );
    if let (Some(a), Some(b)) = (left_bytes, right_bytes) {
        let mut joined = Vec::with_capacity(a.len() + b.len());
        joined.extend_from_slice(&a);
        joined.extend_from_slice(&b);
        return Ok(instance.new_bytes(&joined));
    }
    // **序列拼接收子类**（round 104）：参照 `list.__add__` 对 **list 子类**同样成立 ✓
    //（官方 `test_xml_dom_minicompat` 的 `NodeList + list`／`list + NodeList` ✓；结果给**普通 list** ✓
    // —— 除非子类自己覆写了 `__add__` ✓，那条在 `binary_override` 已先走 ✓）。
    let is_list_type = |ty: NonNull<crate::TypeObject>| {
        instance.hot_type(HotId::List)
            .is_some_and(|base| instance.is_subtype(ty, base))
    };
    if is_list_type(left_type) && is_list_type(right_type) {
        // SAFETY: 类型身份已确认。
        let (a, b) = unsafe {
            (
                &*left.as_ptr().cast::<ListObject>(),
                &*right.as_ptr().cast::<ListObject>(),
            )
        };
        let mut items: Vec<NonNull<Header>> = Vec::with_capacity(a.len() + b.len());
        for index in 0..a.len() {
            if let Some(item) = a.item(index) {
                // SAFETY: 值由列表持有，存活；新列表要自己那份。
                unsafe { instance.incref_object(item.as_ptr()) };
                items.push(item);
            }
        }
        for index in 0..b.len() {
            if let Some(item) = b.item(index) {
                // SAFETY: 同上。
                unsafe { instance.incref_object(item.as_ptr()) };
                items.push(item);
            }
        }
        return Ok(instance.new_list(items));
    }
    // 同上：**tuple 子类**也按 `tuple.__add__` 拼接 ✓（结果给普通 tuple ✓）。
    let is_tuple_type = |ty: NonNull<crate::TypeObject>| {
        instance.hot_type(HotId::Tuple)
            .is_some_and(|base| instance.is_subtype(ty, base))
    };
    if is_tuple_type(left_type) && is_tuple_type(right_type) {
        // SAFETY: 类型身份已确认。
        let (a, b) = unsafe {
            (
                &*left.as_ptr().cast::<TupleObject>(),
                &*right.as_ptr().cast::<TupleObject>(),
            )
        };
        let mut items: Vec<NonNull<Header>> = Vec::with_capacity(a.len() + b.len());
        for index in 0..a.len() {
            if let Some(item) = a.item(index) {
                // SAFETY: 同上。
                unsafe { instance.incref_object(item.as_ptr()) };
                items.push(item);
            }
        }
        for index in 0..b.len() {
            if let Some(item) = b.item(index) {
                // SAFETY: 同上。
                unsafe { instance.incref_object(item.as_ptr()) };
                items.push(item);
            }
        }
        return Ok(instance.new_tuple(items));
    }
    arithmetic_public(instance, left, right, "+", opcode)
}
