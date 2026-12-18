// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`dict.__or__(self, other)`（PEP 584）**：两边都是 dict 族 ⇒ 新字典（右侧覆盖 ✓）；
/// 否则 `NotImplemented` ✓（`a.__or__(None)`／`()`／`"BAD"` ✓）。
pub(crate) fn dict_or_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let (receiver, rest) = container_receiver(bound, args);
    let (Some(left), Some(right)) = (receiver, rest.first()) else {
        return Err(instance.raise_builtin_error("TypeError", "__or__ expected 2 arguments"));
    };
    let Some(dict_type) = instance.hot_type(HotId::Dict) else {
        return Ok(instance.retain(instance.not_implemented()));
    };
    if !instance.is_subtype(instance.type_of(*right), dict_type) {
        return Ok(instance.retain(instance.not_implemented()));
    }
    dict_merge(instance, left, *right)
}

/// **`dict.__ror__(self, other)`**：`other | d` —— 镜像 seq：右侧（self）覆盖 ✓。
pub(crate) fn dict_ror_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let (receiver, rest) = container_receiver(bound, args);
    let (Some(right_dict), Some(left)) = (receiver, rest.first()) else {
        return Err(instance.raise_builtin_error("TypeError", "__ror__ expected 2 arguments"));
    };
    let Some(dict_type) = instance.hot_type(HotId::Dict) else {
        return Ok(instance.retain(instance.not_implemented()));
    };
    if !instance.is_subtype(instance.type_of(*left), dict_type) {
        return Ok(instance.retain(instance.not_implemented()));
    }
    dict_merge(instance, *left, right_dict)
}

/// `dict.__getitem__(self, key)`（`obj[key]` 的同一实现 ✓）。
pub fn dict_getitem_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let (receiver, rest) = container_receiver(bound, args);
    let (Some(container), Some(key)) = (receiver, rest.first()) else {
        return Err(instance.raise_builtin_error("TypeError", "__getitem__ expected 2 arguments"));
    };
    crate::executor::subscript::subscript_read(instance, container, *key)
}
/// `dict.__delitem__(self, key)`（`del obj[key]` 的同一实现 ✓）。
pub fn dict_delitem_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let (receiver, rest) = container_receiver(bound, args);
    let (Some(container), Some(key)) = (receiver, rest.first()) else {
        return Err(instance.raise_builtin_error("TypeError", "__delitem__ expected 2 arguments"));
    };
    crate::executor::subscript::subscript_del_inner(instance, container, *key, 0)?;
    Ok(instance.retain(instance.singletons().none()))
}
/// `dict.__eq__(self, other)`：与 `==` **同一处实现** ✓（`values_equal`）。
pub fn dict_eq_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let (receiver, rest) = container_receiver(bound, args);
    let (Some(left), Some(right)) = (receiver, rest.first()) else {
        return Err(instance.raise_builtin_error("TypeError", "__eq__ expected 2 arguments"));
    };
    let Some(dict_type) = instance.hot_type(HotId::Dict) else {
        return Ok(instance.retain(instance.not_implemented()));
    };
    // **活视图代理先同步快照**（round 125）：`.mapping` 是源字典的活视图 ✓。
    // **只对 `mappingproxy` 操作数调**（round 195 真 bug 修 ✗）：先前无条件对两个操作数调 ⇒ 普通 dict 若
    // 复用了已释放代理的地址，会被"陈旧登记"当成活视图而**被写入老源的条目** ✗（`{} != {'foo':'bar'}`）。
    let proxy_type = instance.hot_type(HotId::MappingProxy);
    if proxy_type.is_some_and(|proxy| instance.type_of(left) == proxy) {
        instance.sync_mappingproxy(left);
    }
    if proxy_type.is_some_and(|proxy| instance.type_of(*right) == proxy) {
        instance.sync_mappingproxy(*right);
    }
    if !instance.is_subtype(instance.type_of(*right), dict_type) {
        // 非 dict ⇒ NotImplemented（反射走对方的 `__eq__` ✓，与参照一致 ✓）。
        return Ok(instance.retain(instance.not_implemented()));
    }
    // **键按 `==` 协议查、值递归**（round 120）：先前走 `values_equal_public` 的**纯结构**口径 ✗
    // ⇒ 键的 `__eq__` 抛异常被吞 ✗（`test_dict.test_eq` 的 `d1 == d2` ✓）。
    let a = instance.dict_entries(left).unwrap_or_default();
    let b = instance.dict_entries(*right).unwrap_or_default();
    if a.len() != b.len() {
        return Ok(instance.new_bool(false));
    }
    // **按"表槽位"取值，不要拿 `dict_entries()` 活条目快照按下标索引**（round 215 真 bug 修 ✗）：
    // `dict_lookup_key_checked` 给的是**表槽位**（含 tombstone 语义 ✓）；`dict_entries()` 是活条目
    // 压缩版 ⇒ 有删除的字典（`Counter` 里 `del` 过 ✓）槽位与下标错位 ⇒ 取到错项/None ⇒ `==` 假 ✗
    //（`test_collections.TestCounter.test_basics` 的 `c == dict(...)` 实测 ✓）。
    // SAFETY: right 是存活 dict（上面判过子类型）。
    let right_object = unsafe { &*right.as_ptr().cast::<crate::builtin_objects::DictObject>() };
    for (key, value) in a {
        let Some(position) = instance.dict_lookup_key_checked(*right, key)? else {
            return Ok(instance.new_bool(false));
        };
        let Some((_, other_value)) = right_object.entry(position) else {
            return Ok(instance.new_bool(false));
        };
        if !crate::executor::protocol::equality_public(instance, value, other_value)? {
            return Ok(instance.new_bool(false));
        }
    }
    Ok(instance.new_bool(true))
}
/// `dict.__setitem__(self, key, value)`（`obj[key] = v` 的同一实现 ✓）。
pub fn dict_setitem_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let (receiver, rest) = container_receiver(bound, args);
    let (Some(container), Some(key), Some(value)) = (receiver, rest.first(), rest.get(1)) else {
        return Err(instance.raise_builtin_error("TypeError", "__setitem__ expected 3 arguments"));
    };
    reject_unhashable_key(instance, *key)?;
    // **内建实现直奔"原始写"** ✓（第 702 轮 ✗ 修）：`dict.__setitem__` 是**内建实现** ✓ ——
    // 覆盖版 `__setitem__` 结尾常写 `dict.__setitem__(self, k, v)` ✓（上游 `enum._EnumDict` 就是 ✓）
    // ⇒ 这里若再走协议 ✗（`subscript_write` 就是"incref ＋ 转协议"✗）⇒ **自递归** ✓（实测
    // `target/recon/nsdict.py` 报 `RecursionError` ✓）。契约照快路：**借用键、接管值** ✓
    // ⇒ 容器先拿一份值的引用 ✓（实参那份归调用方 ✓）；键只在**插入**那一支添引用 ✓。
    // SAFETY: container／key／value 都由调用方保证存活。
    let object = unsafe { &*container.as_ptr().cast::<crate::builtin_objects::DictObject>() };
    let position = object.find_live_position_checked(|existing| {
        crate::executor::values_equal_public(instance, existing, *key)
    })?;
    unsafe { instance.incref_object(value.as_ptr()) };
    match position {
        Some(slot) => {
            if let Some(old) = object.replace_value(slot, *value) {
                unsafe { instance.release_object(old.as_ptr()) };
            }
        }
        None => {
            unsafe { instance.incref_object(key.as_ptr()) };
            instance.dict_insert_raw(container, *key, *value);
        }
    }
    Ok(instance.retain(instance.singletons().none()))
}
/// **`dict.__init__`**（第 104 轮真实现；task-1 补**关键字实参**）：源可以是**映射**（dict 族 ✓），
/// 也可以是**成对的可迭代** ✓（`dict([("a", 1)])` ✓）；**关键字实参最后并入、同名键覆盖** ✓
/// （`dict({"a": 1}, a=2, b=3)` ⇒ `{"a": 2, "b": 3}` ✓）；无实参 ⇒ 什么都不做 ✓。
/// 返回 `None` ✓（`__init__` 的口径 ✓）。
///
/// 动因 ✓：`dict.__new__` 只管建**空映射** ✓（第 99 轮照参照改的 ✓）⇒ 填内容必须由 `__init__` 做 ✓，
/// 而 `dict` 先前**没有自己的 `__init__`** ✗（继承 `object` 的空操作 ✗）⇒ `D([("a", 1)])` 会**静默**给出
/// 空字典 ✗（比报错更糟 ✓，探针当场抓到 ✓）。
///
/// **关键字实参为什么必须有**（task-1）：官方 `Lib/argparse.py` 的
/// `dict(kwargs, dest=dest, option_strings=[])` 走**这一处** ✓ —— 先前 `_kwargs` 整份没读 ✗
/// ⇒ 建出来的字典缺 `dest` ⇒ 官方 `unittest.main()` 当场 `KeyError: 'dest'` ✗。
pub fn dict_init_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    // **`self` 从哪来** ✓：本层的**实例化**会把实例**也放进 `args[0]`** ✓（`bound` 另有其一 ✓，
    // 见 `object_init_native` 的说明 ✓）⇒ 两条都要认 ✓；用户实参是 `self` 之后的那些 ✓。
    let (target, rest) = match bound {
        Some(this) => (this, args),
        None => match args.split_first() {
            Some((this, rest)) => (*this, rest),
            None => {
                return Err(instance.raise_builtin_error("TypeError", "descriptor needs an argument"))
            }
        },
    };
    // **位置实参最多 1 个** ✓（参照 3.14.4 实测：`dict({}, {})` ⇒
    // `TypeError: dict expected at most 1 argument, got 2` ✓）。先判个数再碰源 ✓。
    if rest.len() > 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("dict expected at most 1 argument, got {}", rest.len()),
        ));
    }
    if let Some(source) = rest.first().copied() {
        // **映射协议**（`keys()`）：参照的 `dict(m)` 接受**任何有 `keys()` 的映射** ✓ ——
        // dict 子类（`OrderedDict`／`CustomReversedDict`，键**顺序**要沿用 ✓ round 123）与
        // `MutableMapping` 实现（`os.environ` 的 `_Environ.copy()` 就是 `dict(self)` ✓）都走这条
        // （`test_graphlib` 的 `os.environ.copy()` 先前落进"可迭代对"分支 ✗ ⇒
        // `ValueError: dictionary update sequence element does not have length 2` ✓）。
        // 精确 `dict` 仍走 entries 快路 ✓。
        let exact_dict = Some(instance.type_of(source)) == instance.hot_type(HotId::Dict);
        let mapping_source = if exact_dict {
            None
        } else {
            mapping_keys(instance, source)?
        };
        if let Some(keys) = mapping_source {
            for key in keys {
                let value = crate::executor::subscript::subscript_read(instance, source, key)?;
                instance.retain(key);
                dict_put_owned(instance, target, key, value)?;
            }
        } else if let Some(entries) = instance.dict_entries(source) {
            for (key, value) in entries {
                // SAFETY: 键值由源字典持有；目标要自己那两份 ✓。
                unsafe {
                    instance.incref_object(key.as_ptr());
                    instance.incref_object(value.as_ptr());
                }
                // **按"已存在就换值"写** ✓：`dict.__init__` 是 update 语义 ✓
                //（对**已有内容的字典**再 `__init__` 不该长出重复键 ✓）。
                dict_put_owned(instance, target, key, value)?;
            }
        } else {
            let Some(items) = instance.iterable_items(source)? else {
                let name = instance.type_name(instance.type_of(source));
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("'{name}' object is not iterable"),
                ));
            };
            for (index, pair) in items.iter().enumerate() {
                let parts = match instance.iterable_items(*pair) {
                    Ok(Some(parts)) => parts,
                    Ok(None) => {
                        return Err(with_update_note(
                            instance,
                            instance.raise_builtin_error(
                                "TypeError",
                                "cannot convert dictionary update sequence element to a sequence",
                            ),
                            index,
                        ))
                    }
                    Err(error) => return Err(with_update_note(instance, error, index)),
                };
                if parts.len() != 2 {
                    return Err(instance.raise_builtin_error(
                        "ValueError",
                        "dictionary update sequence element does not have length 2",
                    ));
                }
                // SAFETY: 两个元素由 `pair` 持有；目标要自己那两份 ✓。
                unsafe {
                    instance.incref_object(parts[0].as_ptr());
                    instance.incref_object(parts[1].as_ptr());
                }
                // 同上 ✓：成对可迭代里的**重复键 ⇒ 后者覆盖** ✓（参照实测：
                // `dict([("a",1),("a",2)])` ⇒ `{"a": 2}` ✓）。
                dict_put_owned(instance, target, parts[0], parts[1])?;
            }
        }
    }
    // **关键字实参最后并入** ✓（参照实测：`dict(mapping, **kw)` 里 kw **覆盖**同名键 ✓）。
    // 引用账照源字典那段 ✓：键、值各留一份再交给字典 ✓；`dict_put_owned` 在"键已存在"时
    // 归还多留的那份键并释放旧值 ✓。
    for (key, value) in kwargs {
        // **关键字名必须是 str** ✓（round 120）：`dict(**{1: 2})` 参照报 TypeError ✓
        //（`test_invalid_keyword_arguments` ✓）。
        if instance.text_of(*key).is_none() {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "keywords must be strings",
            ));
        }
        instance.retain(*key);
        instance.retain(*value);
        dict_put_owned(instance, target, *key, *value)?;
    }
    Ok(instance.retain(instance.singletons().none()))
}
pub fn dict_fromkeys_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let Some(source) = args.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "fromkeys expected at least 1 argument, got 0",
        ));
    };
    let value = match args.get(1) {
        Some(given) => {
            // SAFETY: given 是存活对象；下面交给字典时要多一份引用 ✓。
            unsafe { instance.incref_object(given.as_ptr()) };
            *given
        }
        None => instance.retain(instance.singletons().none()),
    };
    let source_ty = instance.type_name(instance.type_of(*source));
    // **键一律收成"本函数持有一份引用"的形态** ✓（下面 `dict_insert_raw` 接管一份 ✓）——
    // 容器分支从容器**借用** ⇒ 收集时 incref ✓；其它可迭代分支（`P3-41` round 41：通用迭代器协议 ✓）
    // 交出来的本来就是新引用 ✓。
    let keys: Vec<NonNull<Header>> = match source_ty.as_str() {
        "list" | "tuple" | "set" | "frozenset" | "dict" => {
            let borrowed: Vec<NonNull<Header>> = match source_ty.as_str() {
                "list" => unsafe { &*source.as_ptr().cast::<ListObject>() }.items().to_vec(),
                "tuple" => unsafe { &*source.as_ptr().cast::<TupleObject>() }.items().to_vec(),
                "set" | "frozenset" => {
                    unsafe { &*source.as_ptr().cast::<SetObject>() }.items().to_vec()
                }
                _ => unsafe { &*source.as_ptr().cast::<DictObject>() }
                    .entries()
                    .into_iter()
                    .map(|(key, _)| key)
                    .collect::<Vec<NonNull<Header>>>(),
            };
            for key in &borrowed {
                // SAFETY: key 由源容器持有，存活；这里新增一份交给本函数。
                unsafe { instance.incref_object(key.as_ptr()) };
            }
            borrowed
        }
        _ => {
            // **通用可迭代**（`dict.fromkeys(range(3))`、生成器、`itertools.count()` 一类 ✓）：
            // 走执行器**同一处**的迭代协议 ✓（`test_tempfile` 的 `_RandomNameSequence` 就卡在这 ✓）。
            let iterator = match instance.iter_object(*source) {
                Ok(iterator) => iterator,
                Err(error) => {
                    // SAFETY: value 的这份引用由本函数持有。
                    unsafe { instance.release_object(value.as_ptr()) };
                    return Err(error);
                }
            };
            let mut collected: Vec<NonNull<Header>> = Vec::new();
            loop {
                match instance.advance_iterator(iterator)? {
                    Some(item) => collected.push(item),
                    None => break,
                }
            }
            // SAFETY: iterator 的这份引用由本函数持有。
            unsafe { instance.release_object(iterator.as_ptr()) };
            collected
        }
    };
    // **类方法口径**（round 122）：`dictlike.fromkeys(...)` 要交 **dictlike 实例** ✓、
    // `mydict.fromkeys(...)`（覆写 `__new__` 返回 UserDict）要交 UserDict ✓ —— 先前一律
    // `instance.new_dict()` ✗（`test_fromkeys` 的 `assertIsInstance` ✓）。做法：按绑定类
    // **走正常实例化**（`call_value`：`cls(...)`，`__new__`／`__init__` 覆写都生效 ✓）。
    let class_header = match bound.and_then(|value| instance.as_type(value)) {
        Some(ty) => ty.cast::<Header>(),
        None => match instance.hot_type(HotId::Dict) {
            Some(ty) => ty.cast::<Header>(),
            None => return Err(instance.raise_builtin_error("RuntimeError", "dict 类型不可用")),
        },
    };
    let mapping = crate::executor::call::call_value(instance, class_header, &[], &[])?;
    for key in keys {
        // **重复键自然合并**（`d[k] = v` 语义 ✓）：`dict.fromkeys([1, 1])` ⇒ 一个键 ✓。
        // **走统一的属性写通道**（dict 与任意映射子类都适用：`UserDict.__setitem__` ✓）；
        // `subscript_write` 自己 retain 一份 value ✓。
        if let Err(error) = crate::executor::subscript::subscript_write(instance, mapping, key, value) {
            // SAFETY: key 这份引用由本函数持有。
            unsafe { instance.release_object(key.as_ptr()) };
            unsafe { instance.release_object(value.as_ptr()) };
            return Err(error);
        }
        // SAFETY: key 这份引用由本函数持有。
        unsafe { instance.release_object(key.as_ptr()) };
    }
    // 最初那份 value 归还 ✓。
    unsafe { instance.release_object(value.as_ptr()) };
    Ok(mapping)
}

/// 若对象是**带 `keys()` 的映射** ⇒ 返回它的键列表（新引用，调用方负责释放）；否则 `None`。
pub(crate) fn mapping_keys(
    instance: &Instance,
    object: NonNull<Header>,
) -> Result<Option<Vec<NonNull<Header>>>, crate::ExecError> {
    // **探测失败要还异常**（round 256 真泄漏修 ✗；round 77 同族）：`attribute_lookup` 失败时
    // `Err(Raised)` 持有一份异常引用（`pending_exception` 槽另有一份）—— 这里先前 `let Ok(...) else`
    // 直接丢掉 ✗ ⇒ 每次探测失败漏一颗 `AttributeError`（其回溯链再钉住整帧）。统一 `discard_error` ✓。
    let found = match crate::executor::attribute_lookup(instance, object, "keys") {
        Ok(found) => found,
        Err(error) => {
            crate::executor::runtime::discard_error(instance, &error);
            return Ok(None);
        }
    };
    let view = match found {
        crate::executor::Attribute::Method { function, this } => {
            crate::executor::call::call_callable(instance, function, Some(this), Vec::new(), Vec::new(), 0)?
        }
        crate::executor::Attribute::Value(method) | crate::executor::Attribute::Owned(method) => {
            crate::executor::call::call_callable(instance, method, Some(object), Vec::new(), Vec::new(), 0)?
        }
    };
    let iterator = match crate::executor::iter::iter_value(instance, view) {
        Ok(iterator) => iterator,
        Err(error) => {
            crate::executor::runtime::discard_error(instance, &error);
            // 参照实测（3.14.4）：`{}.update(M())` 且 `M.keys()` 返回非可迭代 ⇒
            // `TypeError: M.keys() returned a non-iterable (type int)` ✓
            let object_name = instance.type_name(instance.type_of(object));
            let view_name = instance.type_name(instance.type_of(view));
            // SAFETY: view 是本函数刚拿到的新引用。
            unsafe { instance.release_object(view.as_ptr()) };
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("{object_name}.keys() returned a non-iterable (type {view_name})"),
            ));
        }
    };
    unsafe { instance.release_object(view.as_ptr()) };
    let mut keys = Vec::new();
    loop {
        match crate::executor::advance_iterator(instance, iterator, 0)? {
            Some(item) => keys.push(item),
            None => break,
        }
    }
    unsafe { instance.release_object(iterator.as_ptr()) };
    Ok(Some(keys))
}

/// **`d.__ior__(other)`**（round 118）：`|=` 的**属性面**（`test_merge_operator` 的
/// `a.__ior__(None)`／`a.__ior__(())`／`a.__ior__("BAD")` ✓）；原地并入并交回自身 ✓。
pub(crate) fn dict_ior_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let (receiver, rest) = container_receiver(bound, args);
    let Some(mapping) = receiver else {
        return Err(instance.raise_builtin_error("TypeError", "__ior__ expected 2 arguments"));
    };
    let Some(other) = rest.first().copied() else {
        return Err(instance.raise_builtin_error("TypeError", "__ior__ expected 2 arguments"));
    };
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error("TypeError", "__ior__ takes no keyword arguments"));
    }
    // **统一走 `dict_update_native`**（round 109 真 bug 修 ✗）：它按"dict 条目 → 有 `keys()` 的映射 →
    // 可迭代键值对"三档处理 ✓。先前这里对"非 dict"直接落 `dict_update_sequence` ✗ ⇒ 对**有 `keys()`
    // 但没有 `__iter__`** 的映射（`Mapping` 只实现 `keys`／`__getitem__`）会走**旧式序列协议**
    // （`__getitem__(0), __getitem__(1), …` 永不 `IndexError`）⇒ **死循环** ✗
    // （`test_dict` 的 `d |= Mapping()`／inplace_shapes 的 `dict_inplace_or_agrees` 实测挂起 ✓）。
    let result = dict_update_native(instance, Some(mapping), &[other], kwargs)?;
    instance.release(result);
    Ok(instance.retain(mapping))
}

/// **类级访问的适配器**（round 118）：`dict.items(d)` 一类**未绑定**调用要能工作 ✓ ——
/// 参照的 dict 方法都是 `METH` 形态，可以从类型上取 ✓（`test_container_iterator` 的
/// `dict.items(container)` ✓）。适配器只把"未绑定形态的 args[0]"挪成接收者，逻辑全在原实现 ✓。
macro_rules! class_level_dict_method {
    ($name:ident, $inner:path) => {
        fn $name(
            instance: &Instance,
            bound: Option<NonNull<Header>>,
            args: &[NonNull<Header>],
            kwargs: &[(NonNull<Header>, NonNull<Header>)],
        ) -> Result<NonNull<Header>, crate::ExecError> {
            let (receiver, rest) = container_receiver(bound, args);
            $inner(instance, receiver, rest, kwargs)
        }
    };
}
class_level_dict_method!(class_get_native, dict_get_native);
class_level_dict_method!(class_keys_native, dict_keys_native);
class_level_dict_method!(class_values_native, dict_values_native);
class_level_dict_method!(class_items_native, dict_items_native);
class_level_dict_method!(class_clear_native, dict_clear_native);
class_level_dict_method!(class_copy_native, dict_copy_native);
class_level_dict_method!(class_pop_native, dict_pop_native);
class_level_dict_method!(class_popitem_native, dict_popitem_native);
class_level_dict_method!(class_setdefault_native, dict_setdefault_native);
class_level_dict_method!(class_update_native, dict_update_native);

/// 类级注册表（名字 → 适配器）：给 `instance/bootstrap.rs` 挂 dict 类型命名空间用 ✓。
pub(crate) const CLASS_LEVEL_METHODS: &[(&str, crate::NativeFn)] = &[
    ("get", class_get_native as crate::NativeFn),
    ("keys", class_keys_native as crate::NativeFn),
    ("values", class_values_native as crate::NativeFn),
    ("items", class_items_native as crate::NativeFn),
    ("clear", class_clear_native as crate::NativeFn),
    ("copy", class_copy_native as crate::NativeFn),
    ("pop", class_pop_native as crate::NativeFn),
    ("popitem", class_popitem_native as crate::NativeFn),
    ("setdefault", class_setdefault_native as crate::NativeFn),
    ("update", class_update_native as crate::NativeFn),
    ("__ior__", dict_ior_native as crate::NativeFn),
];
