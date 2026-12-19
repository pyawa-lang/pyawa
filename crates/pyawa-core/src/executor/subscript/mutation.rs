// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 按路线执行下标**写**（`value` 的接管契约：无论成败都归这个函数处理）。
pub(crate) fn dispatch_set(
    instance: &Instance,
    route: SubscriptRoute,
    container: NonNull<Header>,
    container_type: NonNull<crate::TypeObject>,
    key: NonNull<Header>,
    value: NonNull<Header>,
    opcode: u8,
) -> Result<(), ExecError> {
    match route {
        // **用户覆写 `__setitem__`**（round 114）：调用前后都要归还 `value` ✓。
        SubscriptRoute::User => {
            let outcome =
                crate::executor::call::call_object_method(instance, container, "__setitem__", &[key, value]);
            release(instance, value);
            if let Some(result) = outcome? {
                release(instance, result);
            }
            return Ok(());
        }
        SubscriptRoute::List => {
            // SAFETY: 类型身份已确认。
            let object = unsafe { &*container.as_ptr().cast::<ListObject>() };

            // **切片写**（`a[i:j] = …`）：键是 `slice` 时替换那一整段（长度可与原段不同；
            // 带步长的"扩展切片"要求长度相等——消息照参照实测）
            if Some(unsafe { key.as_ref() }.ty()) == instance.hot_type(HotId::Slice) {
                // **先物化右值、再按"当前"列表算切片边界**（round 112 真 bug 修 ✗）：参照的字节码
                // 次序是 `LOAD 右值 → LOAD 目标/切片 → STORE_SUBSCR` ✓ —— 扩展切片赋值的长度检查发生在
                // **右值完全求值之后** ✓。先前先 `slice_bounds`（缓存旧长度）✗ ⇒ 右值的迭代把列表清空后
                // 仍按旧长度对位 ⇒ 长度不等也不报 `ValueError` ✗（`test_list.test_list_index_modifing_operand` ✓）。
                let items = match sequence_items(instance, value, opcode) {
                    Ok(items) => items,
                    Err(error) => {
                        release(instance, value);
                        return Err(error);
                    }
                };
                let bounds = slice_bounds(instance, key, object.len());
                let (start, stop, step) = match bounds {
                    Ok(bounds) => bounds,
                    Err(error) => {
                        for item in items {
                            release(instance, item);
                        }
                        release(instance, value);
                        return Err(error);
                    }
                };
                release(instance, value);
                if step == 1 {
                    let count = (stop - start).max(0) as usize;
                    for _ in 0..count {
                        if let Some(old) = object.remove(start as usize) {
                            release(instance, old);
                        }
                    }
                    for (offset, item) in items.into_iter().enumerate() {
                        object.insert(start as usize + offset, item);
                    }
                } else {
                    let positions = slice_positions(start, stop, step);
                    if positions.len() != items.len() {
                        let (given, expected) = (items.len(), positions.len());
                        for item in items {
                            release(instance, item);
                        }
                        return Err(instance.raise_builtin_error(
                            "ValueError",
                            &format!(
                                "attempt to assign sequence of size {given} to extended slice of size {expected}"
                            ),
                        ));
                    }
                    for (position, item) in positions.into_iter().zip(items) {
                        if let Some(old) = object.replace(position, item) {
                            release(instance, old);
                        }
                    }
                }
                return Ok(());
            }

            // **下标走完整 `__index__` 协议**（round 106）：参照 `lst[obj]` 对实现了 `__index__`
            // 的对象也成立 ✓ —— 先前 `index_payload` 只认整数 ✗ ⇒ `TypeError`／"未接线" ✗
            //（官方 `test_list` 的 `_index` 一类用例 ✓）。
            let index = match scalar_index(instance, key, "list") {
                Ok(index) => index,
                Err(error) => {
                    release(instance, value);
                    return Err(error);
                }
            };
            let length = object.len();
            let position = match normalize_index(index, length) {
                Some(position) => position,
                None => {
                    release(instance, value);
                    return Err(raise_builtin(instance, "IndexError", "list index out of range"));
                }
            };
            if let Some(old) = object.replace(position, value) {
                release(instance, old);
            }
            return Ok(());
        }
        // **`deque` 的下标写**（round 203）：参照 `d[i] = v`（负下标照旧归一 ✓；越界 `IndexError`）。
        SubscriptRoute::Deque => {
            // SAFETY: 类型身份已确认。
            let object = unsafe { &*container.as_ptr().cast::<crate::builtin_objects::DequeObject>() };
            let index = match scalar_index(instance, key, "deque") {
                Ok(index) => index,
                Err(error) => {
                    release(instance, value);
                    return Err(error);
                }
            };
            let position = match normalize_index(index, object.len()) {
                Some(position) => position,
                None => {
                    release(instance, value);
                    return Err(raise_builtin(
                        instance,
                        "IndexError",
                        "deque assignment index out of range",
                    ));
                }
            };
            if let Some(old) = object.replace(position, value) {
                release(instance, old);
            }
            return Ok(());
        }
        // **只有"用的就是 `dict` 自己那份 `__setitem__`"才走快路** ✓（第 702 轮 ✗ 修）：
        // `dict` 的**子类**若覆盖了 `__setitem__` ✓（上游 `enum._EnumDict` 就是 ✓）⇒ 必须交给它 ✓
        // —— 先前一律走内建快路 ✗ ⇒ 覆盖版的副作用被吞掉 ✓（实测 `nsdict.py` ✓）。
        SubscriptRoute::Dict => {
            // 不可哈希的键 ⇒ 参照的 `TypeError` ✓（task-46）；`value` 的接管契约在错误路上要还掉 ✓。
            if let Err(error) = crate::builtin::dict::reject_unhashable_key(instance, key) {
                release(instance, value);
                return Err(error);
            }
            // SAFETY: 同上。
            let object = unsafe { &*container.as_ptr().cast::<DictObject>() };
            // **按哈希索引查 ＋ 用户 `__eq__`**（round 71）：同键判定走完整协议 ✓
            //（`d['halibut']=1; d[Proxy()]=2` 之类用户 `__eq__` 的键才与参照一致 ✓）。
            let (position, computed_hash) = match crate::builtin::dict::dict_position_with_protocol(
                instance, container, key,
            ) {
                Ok(found) => found,
                Err(error) => {
                    release(instance, value);
                    return Err(error);
                }
            };
            match position {
                Some(slot) => {
                    if let Some(old) = object.replace_value(slot, value) {
                        release(instance, old);
                    }
                    // 键已在表里：**调用方那份键的引用仍归调用方**（本函数借用键，见下）
                }
                None => {
                    // **契约**：`subscript_set` **借用键**、**接管值**。
                    // `insert_raw`／`insert_hashed` 是"转移"语义（收下传进去的那份引用），所以这里必须先为字典
                    // 新增一份键——否则调用方随后释放自己的键，字典里就留下一个**悬垂键指针**
                    // （症状：键对象被释放后地址被别的字符串复用，查键会"命中"不相干的键）。
                    // SAFETY: key 由调用方保证存活。
                    unsafe { instance.incref_object(key.as_ptr()) };
                    // **带哈希插入**（`P3-41` round 42）：`insert_raw` 会作废查找索引 ⇒ 造表时每次
                    // 重扫全表 ⇒ O(n²)。能算哈希就增量维护索引 ✓。
                    // **复用上面算好的哈希**（round 121）：每键只算一次 `__hash__` ✓
                    //（`test_setitem_atomic_at_resize` 的 `hash_count == 1` ✓）。
                    match computed_hash {
                        Some(hash) => {
                            object.insert_hashed(key, value, hash);
                        }
                        None => object.insert_raw(key, value),
                    }
                }
            }
            return Ok(());
        }
        // **`__setitem__` 协议回退** ✓（第 641 轮）：内建那几种之外，属性通道里找到 `__setitem__`
        // 就交给它 ✓（与 `__getitem__`／`__call__` 同一条路 ✓）。`re._compiler` 在 `bytearray` 上做切片赋值
        // 先撞的是"`bytearray` 自己还没有可变面" ✗，这条则把**用户类**那半边一次补齐 ✓。
        SubscriptRoute::Attribute => {
        match crate::executor::attribute_lookup(instance, container, "__setitem__") {
            Ok(crate::executor::Attribute::Method { function, this }) => {
                // 三个实参按值交出去 ⇒ 各添一份新引用 ✓（value 由调用方交出的那份**由这里接手** ✓）。
                // SAFETY: key／container 是帧值栈上的存活对象。
                unsafe { instance.incref_object(key.as_ptr()) };
                unsafe { instance.incref_object(container.as_ptr()) };
                return crate::executor::call::call_callable(
                    instance,
                    function,
                    Some(this),
                    vec![key, value],
                    Vec::new(),
                    opcode,
                )
                .map(|_| ());
            }
            Ok(crate::executor::Attribute::Value(method))
            | Ok(crate::executor::Attribute::Owned(method)) => {
                // SAFETY: key 是帧值栈上的存活对象。
                unsafe { instance.incref_object(key.as_ptr()) };
                return crate::executor::call::call_callable(
                    instance,
                    method,
                    Some(container),
                    vec![key, value],
                    Vec::new(),
                    opcode,
                )
                .map(|_| ());
            }
            Err(error) => {
                // **探针丢异常要还引用**（round 198 真泄漏修 ✗）。
                crate::executor::runtime::discard_error(instance, &error);
            }
        }
        release(instance, value);
        if instance.is_subtype(container_type, instance.hot_type(HotId::Tuple).expect("tuple 已登记")) {
            // **要抛真正的 `TypeError`** ✓（第 668 轮修 ✗）：先前报 `ExecError::Unsupported` ✗ ⇒
            // 参照的 `try: t[0] = 1 / except TypeError` **抓不住** ✓（`Lib/re` 一族遍地是这种写法 ✓）；
            // 消息照参照 ✓（`'tuple' object does not support item assignment` ✓）。
            return Err(instance.raise_builtin_error(
                "TypeError",
                "'tuple' object does not support item assignment",
            ));
        }
        Err(ExecError::Unsupported {
            opcode,
            what: "下标赋值只接线了 list／dict",
        })
        }
        // 读专用路线：`resolve_set_route` 与形状表的写条目都不会产出它们。
        SubscriptRoute::Tuple
        | SubscriptRoute::TypeAlias
        | SubscriptRoute::Str
        | SubscriptRoute::Bytes
        | SubscriptRoute::TypeDunder => unreachable!("写路径的路线只有 list／deque／dict／属性通道"),
    }
}

/// **内建下标写**（不派发用户覆写）：原生 `dict.__setitem__`／`list.__setitem__` 走这里 ✓。
pub(crate) fn subscript_set_inner(
    instance: &Instance,
    container: NonNull<Header>,
    key: NonNull<Header>,
    value: NonNull<Header>,
    opcode: u8,
) -> Result<(), ExecError> {
    // SAFETY: 三个都是帧值栈上的存活对象。
    let container_type = unsafe { container.as_ref() }.ty();
    let route = resolve_set_route(instance, container_type);
    dispatch_set(instance, route, container, container_type, key, value, opcode)
}

/// **阶段 0 形状 IC**：解释器 `STORE_SUBSCR` 的入口（语义与 [`subscript_set`] 一致）。
pub(crate) fn subscript_set_cached(
    instance: &Instance,
    frame: &crate::Frame,
    container: NonNull<Header>,
    key: NonNull<Header>,
    value: NonNull<Header>,
    opcode: u8,
) -> Result<(), ExecError> {
    // SAFETY: container 是帧值栈上的存活对象。
    let container_type = unsafe { container.as_ref() }.ty();
    let offset = frame.instruction_pointer();
    let route = recall_route(instance, frame, offset, container_type, KIND_SUBSCRIPT_SET).unwrap_or_else(|| {
        let route = if user_overrides_subscript(instance, container_type, "__setitem__") {
            SubscriptRoute::User
        } else {
            resolve_set_route(instance, container_type)
        };
        remember_route(instance, frame, offset, container_type, KIND_SUBSCRIPT_SET, route);
        route
    });
    dispatch_set(instance, route, container, container_type, key, value, opcode)
}

/// 下标**删**（`DELETE_SUBSCR`）。
pub fn subscript_del(
    instance: &Instance,
    container: NonNull<Header>,
    key: NonNull<Header>,
    opcode: u8,
) -> Result<(), ExecError> {
    let container_type = unsafe { container.as_ref() }.ty();
    // **用户覆写 `__delitem__` 优先**（round 114）。
    if user_overrides_subscript(instance, container_type, "__delitem__") {
        if let Some(result) =
            crate::executor::call::call_object_method(instance, container, "__delitem__", &[key])?
        {
            release(instance, result);
        }
        return Ok(());
    }
    subscript_del_inner(instance, container, key, opcode)
}

/// **内建下标删**（不派发用户覆写）：原生 `dict.__delitem__`／`list.__delitem__` 走这里 ✓。
pub fn subscript_del_inner(
    instance: &Instance,
    container: NonNull<Header>,
    key: NonNull<Header>,
    opcode: u8,
) -> Result<(), ExecError> {
    // SAFETY: 两个都是帧值栈上的存活对象。
    let container_type = unsafe { container.as_ref() }.ty();

    if instance.is_subtype(container_type, instance.hot_type(HotId::List).expect("list 已登记")) {
        // SAFETY: 类型身份已确认。
        let object = unsafe { &*container.as_ptr().cast::<ListObject>() };
        // **切片删除**（第 311 轮）：`del x[a:b]`／`del x[a:b:c]` —— 参照与**切片写**同一套边界口径 ✓
        //（`Lib/asyncio/base_events.py:173` 的 `del addrinfos_lists[0][:first - 1]` 正卡在这，
        // 那一族 **35** 个模块 ✓）。先前落到"下标必须是整数"那条 ✗。
        if Some(unsafe { key.as_ref() }.ty()) == instance.hot_type(HotId::Slice) {
            let (start, stop, step) = slice_bounds(instance, key, object.len())?;
            if step == 1 {
                let count = (stop - start).max(0) as usize;
                for _ in 0..count {
                    if let Some(removed) = object.remove(start as usize) {
                        release(instance, removed);
                    }
                }
            } else {
                // **带步长**：从后往前删（下标不会因删除而串位 ✓），长度按参照口径校验 ✓
                let mut positions: Vec<usize> = Vec::new();
                let mut at = start;
                while (step > 0 && at < stop) || (step < 0 && at > stop) {
                    positions.push(at as usize);
                    at += step;
                }
                positions.sort_unstable();
                positions.reverse();
                for position in positions {
                    if let Some(removed) = object.remove(position) {
                        release(instance, removed);
                    }
                }
            }
            return Ok(());
        }
        let index = scalar_index(instance, key, "list")?;
        let length = object.len();
        let position = match normalize_index(index, length) {
            Some(position) => position,
            None => return Err(raise_builtin(instance, "IndexError", "list index out of range")),
        };
        if let Some(removed) = object.remove(position) {
            release(instance, removed);
        }
        return Ok(());
    }
    if instance.is_subtype(container_type, instance.hot_type(HotId::Dict).expect("dict 已登记")) {
        // SAFETY: 同上。
        let object = unsafe { &*container.as_ptr().cast::<DictObject>() };
        // **按哈希索引查**（`P3-41` round 42）。
        let position = match instance.dict_lookup_key_checked(container, key)? {
            Some(position) => position,
            None => {
                // SAFETY: key 是帧值栈上的存活对象。
                unsafe { instance.incref_object(key.as_ptr()) };
                let exception = new_exception_with_args(
                    instance,
                    instance.hot_type(HotId::KeyError).expect("KeyError 已登记"),
                    vec![key],
                );
                return Err(raise(instance, exception));
            }
        };
        if let Some((removed_key, removed_value)) = object.remove(position) {
            release(instance, removed_key);
            release(instance, removed_value);
        }
        return Ok(());
    }
    // **内建类型不支持删除**（第 311 轮）：参照给
    // `TypeError: '<类型>' object does not support item deletion` ✓
    //（实测：`del "abc"[1:2]`／`del (1, 2)[0]` ✓）。用户类那条（`__delitem__`）随后补 ✓。
    // **文案两档**（本机 3.14.4 实测）：整数下标 ⇒ `doesn't support item deletion`；
    // **切片** ⇒ `does not support item deletion` ✗（同一族内 CPython 也不一致 ⇒ 逐字照抄 ✓）。
    let slice_delete = Some(unsafe { key.as_ref() }.ty()) == instance.hot_type(HotId::Slice);
    for name in ["str", "tuple", "bytes", "int", "float", "bool", "NoneType", "frozenset"] {
        if Some(container_type) == instance.type_named(name) {
            let type_name = instance.type_name(container_type);
            let message = if slice_delete {
                format!("'{type_name}' object does not support item deletion")
            } else {
                format!("'{type_name}' object doesn't support item deletion")
            };
            return Err(raise_builtin(instance, "TypeError", &message));
        }
    }
    // **`bytearray` 的删除**（`P3-35`）：`del ba[i]`／`del ba[a:b:c]` ✓（它就是"可变 bytes"）。
    if instance.is_subtype(container_type, instance.hot_type(HotId::ByteArray).expect("bytearray 已登记")) {
        // SAFETY: 类型身份已确认。
        let object = unsafe { &*container.as_ptr().cast::<BytearrayObject>() };
        let mut value = object.value();
        if Some(unsafe { key.as_ref() }.ty()) == instance.hot_type(HotId::Slice) {
            let picks = crate::executor::ctrls::slice_pick_public(instance, key, value.len())?;
            for position in picks.into_iter().rev() {
                value.remove(position);
            }
            return Ok(());
        }
        let index = scalar_index(instance, key, "bytearray")?;
        let position = match normalize_index(index, value.len()) {
            Some(position) => position,
            None => {
                return Err(raise_builtin(
                    instance,
                    "IndexError",
                    "bytearray index out of range",
                ))
            }
        };
        value.remove(position);
        return Ok(());
    }
    // **`__delitem__` 协议**（`P3-35`）：用户类／容器子类（`deque`／自定义映射…）✓。
    // 先于最后那条"未接线"：参照里 `del obj[k]` 一律先问**类型上**的 `__delitem__` ✓。
    if let Some(result) = crate::executor::protocol::call_special_method(
        instance,
        container,
        "__delitem__",
        &[key],
    )? {
        release(instance, result);
        return Ok(());
    }
    // **不可变序列的"下标删除"要报参照的 `TypeError`**（round 218）：`del namedtuple_[0]`
    // 在参照里是 `TypeError: 'tuple' object doesn't support item deletion` ✓；先前落到
    // "未接线" ⇒ 整档中止 ✗（`test_collections.TestNamedTuple.test_readonly` ✓）。
    for (type_name, shown) in [
        ("tuple", "tuple"),
        ("str", "str"),
        ("bytes", "bytes"),
        ("range", "range"),
    ] {
        if instance
            .type_named(type_name)
            .is_some_and(|base| instance.is_subtype(container_type, base))
        {
            return Err(raise_builtin(
                instance,
                "TypeError",
                &format!("'{shown}' object doesn't support item deletion"),
            ));
        }
    }
    Err(ExecError::Unsupported {
        opcode,
        what: "下标删除只接线了 list／dict／bytearray（含 `__delitem__` 协议）",
    })
}

/// **`BC-39` 的 `NB_SUBSCR` 语义**（`pa_gettable` 用）：容器 ＋ 键 ⇒ **新引用**。
///
/// 实参是**借用视图**；异常经 [`ExecError::Raised`] 上抛。
pub fn subscript_read(
    instance: &Instance,
    container: NonNull<Header>,
    key: NonNull<Header>,
) -> Result<NonNull<Header>, ExecError> {
    subscript_get_inner(instance, container, key, 0)
}

/// **`STORE_SUBSCR` 语义**（`pa_settable` 用）：容器 ＋ 键 ＋ 值（值为**借用**，写入时接管新引用）。
pub fn subscript_write(
    instance: &Instance,
    container: NonNull<Header>,
    key: NonNull<Header>,
    value: NonNull<Header>,
) -> Result<(), ExecError> {
    // 值要被容器接管 ⇒ 先为容器新增一份
    // SAFETY: 调用方保证 value 存活。
    unsafe { instance.incref_object(value.as_ptr()) };
    subscript_set(instance, container, key, value, 0)
}
