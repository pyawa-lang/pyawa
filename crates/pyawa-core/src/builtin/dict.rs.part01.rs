use crate::HotId;
use crate::builtin_objects::{DictObject, ListObject, SetObject, TupleObject};
use core::ptr::NonNull;
use crate::header::Header;
use crate::instance::Instance;
use crate::builtin_objects::{bound_dict, container_receiver};

/// **键可哈希性**（task-46）：参照的 `dict` 用哈希表 ⇒ **不可哈希的键必须报 `TypeError`** ✓；
/// 本层 `dict` 是"值相等线性表"（不哈希）⇒ 不查就会**静默接受** ✗ ——
/// `test_decorators.test_memoize` 的 3≠4 正是这条：`saved[args]` 里 `args = ([10],)` 本该抛
/// `TypeError` 走 `except TypeError` 分支（计数 +1），却"命中缓存"⇒ 少算一次 ✗。
///
/// 返回 `(键的类型名, 真正不可哈希的那个类型名)` —— 文案照参照实测：
/// `cannot use 'tuple' as a dict key (unhashable type: 'list')` ✓（嵌套 tuple 报**最内层** ✗ 的那个）。
pub(crate) fn unhashable_key_type(
    instance: &Instance,
    key: NonNull<Header>,
) -> Option<(String, String)> {
    let key_type = instance.type_of(key);
    // **快路**：这几个**精确**内建类型必然可哈希 —— 每次 `d[k]` 都要过这里，而
    // `type_name` 会分配一个 `String`、`type_named` 要算名字哈希 ✗（阶段 0 实测的大头）。
    if instance.hot_type_is(HotId::Int, key_type)
        || instance.hot_type_is(HotId::Str, key_type)
        || instance.hot_type_is(HotId::Bytes, key_type)
        || instance.hot_type_is(HotId::Float, key_type)
        || instance.hot_type_is(HotId::Bool, key_type)
        || instance.hot_type_is(HotId::NoneType, key_type)
    {
        return None;
    }
    // 容器态不可哈希：用热表指针位测（`type_named` 每次要算名字哈希 ✗）。
    for id in [HotId::List, HotId::Dict, HotId::Set, HotId::ByteArray] {
        if instance
            .hot_type(id)
            .is_some_and(|base| instance.is_subtype(key_type, base))
        {
            let key_name = instance.type_name(key_type);
            return Some((key_name.clone(), key_name));
        }
    }
    // tuple 的哈希是递归的 ⇒ 元素不可哈希时整键也不可哈希 ✓（`([1],)` ⇒ 'list' ✗）。
    if instance.hot_type(HotId::Tuple)
        .is_some_and(|base| instance.is_subtype(key_type, base))
    {
        // SAFETY: tuple 子类沿用 tuple 布局（`AB-58` 族）。
        let items = unsafe { &*key.as_ptr().cast::<TupleObject>() };
        for index in 0..items.len() {
            if let Some(item) = items.item(index) {
                if let Some((_, bad)) = unhashable_key_type(instance, item) {
                    let key_name = instance.type_name(key_type);
                    return Some((key_name, bad));
                }
            }
        }
        return None;
    }
    // 用户类 `__hash__ = None` ⇒ 不可哈希 ✓（参照实测：`cannot use 'A' as a dict key (unhashable type: 'A')`）。
    if instance
        .type_lookup(key_type, "__hash__")
        .is_some_and(|hash| hash == instance.singletons().none())
    {
        let key_name = instance.type_name(key_type);
        return Some((key_name.clone(), key_name));
    }
    None
}

/// 不可哈希就报参照文案的 `TypeError`（`dict` 的读／写／`get`／`setdefault`／`in` 共用 ✓）。
pub(crate) fn reject_unhashable_key(
    instance: &Instance,
    key: NonNull<Header>,
) -> Result<(), crate::ExecError> {
    if let Some((key_name, bad)) = unhashable_key_type(instance, key) {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("cannot use '{key_name}' as a dict key (unhashable type: '{bad}')"),
        ));
    }
    Ok(())
}

/// **按值找键的下标** ✓（引擎统一比较口径 ✓）。
/// **带用户 `__eq__` 的键查找**（round 71，可失败）：`d[k] = v`／`MAP_ADD` 一族共用 ✓。
/// 与 [`dict_position`] 的差别只有"用户 `__eq__` 抛错要**原样上抛**" ✓（其余同口径 ✓）。
pub(crate) fn dict_position_with_protocol(
    instance: &Instance,
    mapping: NonNull<Header>,
    key: NonNull<Header>,
) -> Result<(Option<usize>, Option<u64>), crate::ExecError> {
    // 返回算好的哈希一起给调用方 ✓（插入时复用 ⇒ 每键只算一次 `__hash__` ✓）。
    let Some(hash) = crate::executor::values::key_hash_checked(instance, key)? else {
        return Ok((dict_position(instance, mapping, key)?, None));
    };
    // SAFETY: 调用方保证 mapping 是存活的 dict。
    let object = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
    object.ensure_index(|candidate| crate::executor::values::key_hash(instance, candidate));
    for position in object.candidates(hash) {
        let Some((candidate, _)) = object.entry(position) else {
            continue;
        };
        let same = if crate::executor::protocol::has_custom_eq(instance, candidate)
            || crate::executor::protocol::has_custom_eq(instance, key)
        {
            crate::executor::protocol::equality_public(instance, candidate, key)?
        } else {
            crate::executor::values::values_equal_public(instance, candidate, key)?
        };
        if same {
            return Ok((Some(position), Some(hash)));
        }
    }
    Ok((None, Some(hash)))
}

pub(crate) fn dict_position(
    instance: &Instance,
    mapping: NonNull<Header>,
    key: NonNull<Header>,
) -> Result<Option<usize>, crate::ExecError> {
    // **哈希索引 ＋ 用户 `__eq__`**（round 71）：先前**线性扫** ✗ ⇒ `dict(可迭代)`／
    // `dict.__init__`／`update`／下标写都 O(n²)（8000 项 2.6 s；`namedtuple._asdict()` 的
    // 15 万字段因此拖死 `test_collections.test_large_size` ✗）。可哈希走索引 ✓、不可哈希退回线性 ✓。
    let object = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
    if let Some(hash) = crate::executor::values::key_hash(instance, key) {
        object.ensure_index(|candidate| crate::executor::values::key_hash(instance, candidate));
        for position in object.candidates(hash) {
            let Some((candidate, _)) = object.entry(position) else {
                continue;
            };
            let same = if crate::executor::protocol::has_custom_eq(instance, candidate)
                || crate::executor::protocol::has_custom_eq(instance, key)
            {
                crate::executor::protocol::equality_public(instance, candidate, key).unwrap_or(false)
            } else {
                crate::executor::values::values_equal_public(instance, candidate, key)?
            };
            if same {
                return Ok(Some(position));
            }
        }
        return Ok(None);
    }
    // SAFETY: mapping 由调用方保证是本实例的 dict。
    let dict = unsafe { &*mapping.as_ptr().cast::<crate::builtin_objects::DictObject>() };
    dict.find_live_position_checked(|candidate| {
        crate::executor::values::values_equal_public(instance, candidate, key)
    })
}
/// `update(other)`：逐对并入 ✓（**已有的键替换值** ✓，新键插入 ✓；引用规矩照 `insert_raw` ✓）。
/// **A-4 P5c（round 320）**：`dict.update(mapping)` 的 `__getitem__` 挂起续点。
pub(crate) struct DictUpdatePlan {
    pub(crate) target: NonNull<Header>,
    pub(crate) source: NonNull<Header>,
    pub(crate) keys: Vec<NonNull<Header>>,
    pub(crate) index: usize,
    pub(crate) current_key: Option<NonNull<Header>>,
    pub(crate) kwargs: Vec<(NonNull<Header>, NonNull<Header>)>,
}

impl DictUpdatePlan {
    pub(crate) fn for_each_ref(&self, visit: &mut dyn FnMut(*mut Header)) {
        visit(self.target.as_ptr());
        visit(self.source.as_ptr());
        for key in &self.keys { visit(key.as_ptr()); }
        if let Some(key) = self.current_key { visit(key.as_ptr()); }
        for (key, value) in &self.kwargs { visit(key.as_ptr()); visit(value.as_ptr()); }
    }
    pub(crate) fn release(self, instance: &Instance) {
        unsafe {
            instance.release_object(self.target.as_ptr());
            instance.release_object(self.source.as_ptr());
            for key in self.keys { instance.release_object(key.as_ptr()); }
            if let Some(key) = self.current_key { instance.release_object(key.as_ptr()); }
            for (key, value) in self.kwargs {
                instance.release_object(key.as_ptr());
                instance.release_object(value.as_ptr());
            }
        }
    }
}

fn dict_update_mapping_plan(
    instance: &Instance,
    target: NonNull<Header>,
    source: NonNull<Header>,
    keys: Vec<NonNull<Header>>,
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    unsafe { instance.incref_object(target.as_ptr()); instance.incref_object(source.as_ptr()); }
    let mut kw = Vec::new();
    for (key, value) in kwargs.iter().copied() {
        if instance.text_of(key).is_none() {
            unsafe { instance.release_object(target.as_ptr()); instance.release_object(source.as_ptr()); }
            return Err(instance.raise_builtin_error("TypeError", "keywords must be strings"));
        }
        unsafe { instance.incref_object(key.as_ptr()); instance.incref_object(value.as_ptr()); }
        kw.push((key, value));
    }
    let plan = DictUpdatePlan { target, source, keys, index: 0, current_key: None, kwargs: kw };
    drive_dict_update(instance, plan)
}

fn drive_dict_update(instance: &Instance, mut plan: DictUpdatePlan) -> Result<NonNull<Header>, crate::ExecError> {
    loop {
        if let Some(key) = plan.current_key.take() {
            // __getitem__ 的原生返回已由调用方处理；这里只走下一键。
            unsafe { instance.release_object(key.as_ptr()) };
        }
        if plan.index >= plan.keys.len() {
            // kwargs 在映射之后写入（参照顺序）。
            for (key, value) in plan.kwargs.drain(..) {
                dict_put_owned(instance, plan.target, key, value)?;
            }
            plan.release(instance);
            return Ok(instance.retain(instance.singletons().none()));
        }
        let key = plan.keys[plan.index];
        plan.index += 1;
        let method = match crate::executor::attribute_lookup(instance, plan.source, "__getitem__") {
            Ok(crate::executor::Attribute::Method { function, this }) => {
                (function, Some(this), key)
            }
            Ok(crate::executor::Attribute::Value(method))
            | Ok(crate::executor::Attribute::Owned(method)) => (method, Some(plan.source), key),
            Err(error) => {
                plan.release(instance);
                crate::executor::runtime::discard_error(instance, &error);
                return Err(instance.raise_builtin_error("TypeError", "mapping is not subscriptable"));
            }
        };
        let Some(caller) = instance.current_frame() else {
            plan.release(instance);
            return Err(crate::ExecError::Unsupported { opcode: 0, what: "dict.update 缺少当前帧" });
        };
        // SAFETY: caller 正在执行本次 update 调用。
        let caller = unsafe { &*caller.as_ptr().cast::<crate::frame::Frame>() };
        plan.current_key = Some(instance.retain(key));
        caller.set_native_plan(crate::frame::NativePlan::DictUpdate(plan));
        caller.set_call_completion(crate::frame::CallCompletion::NativeChild);
        match crate::executor::call::call_callable(instance, method.0, method.1, vec![instance.retain(method.2)], Vec::new(), 0) {
            Err(crate::ExecError::DeferredScriptCall { frame, result_override, next_default, text_label, native_child: true }) => {
                return Err(crate::ExecError::DeferredScriptCall { frame, result_override, next_default, text_label, native_child: true });
            }
            Err(error) => {
                caller.clear_call_completion(instance);
                caller.clear_native_plan(instance);
                return Err(error);
            }
            Ok(value) => {
                caller.clear_call_completion(instance);
                let mut next = match caller.take_native_plan() {
                    Some(crate::frame::NativePlan::DictUpdate(plan)) => plan,
                    _ => unreachable!("刚存 DictUpdatePlan"),
                };
                let key = next.current_key.take().unwrap();
                dict_put_owned(instance, next.target, key, value)?;
                plan = next;
            }
        }
    }
}

pub(crate) fn resume_dict_update(
    instance: &Instance,
    plan: DictUpdatePlan,
    raw: NonNull<Header>,
) -> Result<NonNull<Header>, crate::ExecError> {
    let mut plan = plan;
    let key = plan.current_key.take().unwrap();
    dict_put_owned(instance, plan.target, key, raw)?;
    drive_dict_update(instance, plan)
}

pub(crate) fn dict_update_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let mapping = bound_dict(instance, bound)?;
    // **参照口径** ✓：`dict.update([other], **kwargs)` —— 两个都可有可无 ✓（`d.update()` 是空操作 ✓；
    // 先前"没有位置实参"直接报 `update expected at most 1 argument, got 0` ✗）。
    if args.len() > 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("update expected at most 1 argument, got {}", args.len()),
        ));
    }
    // **关键字实参也算** ✓（task-25 ① ✓）：`vars(self).update(name=name, value=value, group=group)` ✓
    //（`Lib/importlib/metadata/__init__.py:171` ✓）。
    let mut pairs: Vec<(NonNull<Header>, NonNull<Header>)> = Vec::new();
    // **源 dict 迭代中改键 ⇒ RuntimeError**（round 119）：参照 `d.update(other)` 内部按迭代器
    // 搬 `other`，键的 `__eq__` 若把 `other` 改掉 ⇒ `RuntimeError: dictionary changed size
    // during iteration` ✓（`test_merge_and_mutate` ✓）。这里记一份版本号并逐对比对 ✓；
    // 快照里的键值先各 retain 一份（防源被清空后悬垂 ✓）。
    let mut source_guard: Option<(NonNull<Header>, u64)> = None;
    if let Some(other) = args.first() {
        if let Some(entries) = instance.dict_entries(*other) {
            // SAFETY: other 是存活对象。
            source_guard = Some((
                *other,
                unsafe { &*other.as_ptr().cast::<DictObject>() }.version(),
            ));
            for (key, value) in entries {
                // SAFETY: 键值由源 dict 持有，这里各添一份。
                unsafe {
                    instance.incref_object(key.as_ptr());
                    instance.incref_object(value.as_ptr());
                }
                pairs.push((key, value));
            }
        } else if let Some(keys) = mapping_keys(instance, *other)? {
            // **映射协议** ✓：`keys()` 后的 `__getitem__` 走 `NativePlan::DictUpdate` 续点；
            // kwargs 也由 plan 在映射之后写入（参照顺序）。
            return dict_update_mapping_plan(instance, mapping, *other, keys, kwargs);
        } else {
            // **③ 键值对可迭代**（task-25 ① ✓）：与 `dict |=` 走**同一处真相**
            //（[`dict_update_sequence`] ✓）。`multiprocessing/__init__.py:23` 的
            // `globals().update((name, getattr(...)) for name in __all__)` 正压在这 ✓。
            dict_update_sequence(instance, mapping, *other)?;
        }
    }
    // 关键字实参是**借用** ⇒ 各 retain 一份，与上面各分支统一成"本函数持有" ✓。
    for (key, value) in kwargs.iter().copied() {
        // **关键字名必须是 str** ✓（`d.update(**{1: 2})` 参照报 TypeError ✓）。
        if instance.text_of(key).is_none() {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "keywords must be strings",
            ));
        }
        // SAFETY: 关键字实参由调用方保证存活。
        unsafe {
            instance.incref_object(key.as_ptr());
            instance.incref_object(value.as_ptr());
        }
        pairs.push((key, value));
    }
    for (position, (key, value)) in pairs.iter().copied().enumerate() {
        if let Some((source, version)) = source_guard {
            // SAFETY: source 是存活对象（调用方借用）。
            let current = unsafe { &*source.as_ptr().cast::<DictObject>() }.version();
            if current != version {
                // 失败前把余下的键值引用归还 ✓。
                for (left_key, left_value) in &pairs[position..] {
                    // SAFETY: 这些引用由本函数持有。
                    unsafe {
                        instance.release_object(left_key.as_ptr());
                        instance.release_object(left_value.as_ptr());
                    }
                }
                return Err(instance.raise_builtin_error(
                    "RuntimeError",
                    "dictionary changed size during iteration",
                ));
            }
        }
        // **按键的 `==` 协议找位置**（round 120）：键 `__eq__` 抛异常要原样上抛 ✓
        //（`test_bad_key` 的 `d.update({x2: 2})` ✓）。
        match dict_position_with_protocol(instance, mapping, key)?.0 {
            Some(index) => {
                // SAFETY: 上面刚确认是本实例的 dict。
                let object = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
                // 值那份引用**转交**字典 ✓；键已在字典里 ⇒ 手上这份 key 归还引擎 ✓。
                let replaced = object.set_value_at(index, value);
                // SAFETY: key 是 pairs 持有的那份；value 已转交。
                unsafe { instance.release_object(key.as_ptr()) };
                if let Some(old) = replaced {
                    // SAFETY: 旧值那份引用由本对象持有 ⇒ 归还引擎 ✓。
                    unsafe { instance.release_object(old.as_ptr()) };
                }
            }
            None => {
                // 键值两份引用都由本函数持有 ⇒ `insert_raw` 直接接管 ✓。
                instance.dict_insert_raw(mapping, key, value);
            }
        }
    }
    // **最后一对才触发变异**的形态也要报 ✓（`test_merge_and_mutate` 的 X 键在源末尾 ✓）：
    // 逐对检查只在"下一对开始"时看得到；末尾要补一次 ✓。
    if let Some((source, version)) = source_guard {
        // SAFETY: source 由调用方保证存活。
        let current = unsafe { &*source.as_ptr().cast::<DictObject>() }.version();
        if current != version {
            return Err(instance.raise_builtin_error(
                "RuntimeError",
                "dictionary changed size during iteration",
            ));
        }
    }
    Ok(instance.retain(instance.singletons().none()))
}
/// **给异常额外挂一条 note**（PEP 678；round 122）：dict 更新序列的 TypeError 参照会带
/// `Cannot convert dictionary update sequence element #i to a sequence` ✓
/// （`test_dict.test_update_type_error` 的 `__notes__` ✓）。
fn with_update_note(
    instance: &Instance,
    error: crate::ExecError,
    index: usize,
) -> crate::ExecError {
    if let crate::ExecError::Raised { exception } = &error {
        let note = format!("Cannot convert dictionary update sequence element #{index} to a sequence");
        crate::builtin_objects::add_exception_note(instance, exception.get(), &note);
    }
    error
}

/// 往 `mapping` 写入一对**自有引用**（`key`／`value` 各一份由本函数接管 ✓）。
///
/// 已有键 ⇒ 只替换值（旧值归还引擎 ✓）、手上那份 `key` 也归还 ✓；新键 ⇒ `dict_insert_raw` 接管
/// 两份 ✓。引用账与 `executor::protocol` 的 `|=` 那一份**逐字同一口径** ✓。
fn dict_put_owned(
    instance: &Instance,
    mapping: NonNull<Header>,
    key: NonNull<Header>,
    value: NonNull<Header>,
) -> Result<(), crate::ExecError> {
    // SAFETY: 调用方保证 mapping 是本实例的 dict。
    let object = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
    match dict_position(instance, mapping, key)? {
        Some(index) => {
            if let Some(old) = object.set_value_at(index, value) {
                // SAFETY: 旧值那份引用由本对象持有 ⇒ 归还引擎 ✓。
                unsafe { instance.release_object(old.as_ptr()) };
            }
            // 键已在字典里（不替换键）⇒ 手上这份 key 归还引擎 ✓。
            // SAFETY: key 由调用方转交。
            unsafe { instance.release_object(key.as_ptr()) };
        }
        None => {
            // **增量维护哈希索引**（round 71）：`insert_raw` 会作废索引 ⇒ 下一次查找又 O(n) ✗。
            match crate::executor::values::key_hash(instance, key) {
                Some(hash) => {
                    object.insert_hashed(key, value, hash);
                }
                None => instance.dict_insert_raw(mapping, key, value),
            }
        }
    }
    Ok(())
}

/// **`left | right`（`PEP 584`，task-13）**：**新建**一个 dict —— 先左后右，右侧**覆盖**同名键 ✓；
/// 两侧原对象都**不改** ✓（参照 3.14.4 实测：`{"a": 1} | {"b": 2}` ⇒ `{'a': 1, 'b': 2}` ✓，
/// `{"a": 1, "c": 3} | {"a": 2}` ⇒ `{'a': 2, 'c': 3}` ✓）。
///
/// 与 `dict.update`／`dict.__init__` 走**同一处真相**（[`dict_put_owned`] 的"已存在就换值" ✓）——
/// 不另写一套覆盖／引用账 ✓。两边都必须是 **dict 族**（子类也算 ✓；由调用方
/// [`crate::executor::arithmetic::arithmetic_public`] 用 `dict_entries` 判型 ✓）。
pub(crate) fn dict_merge(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
) -> Result<NonNull<Header>, crate::ExecError> {
    let merged = instance.new_dict();
    for source in [left, right] {
        for (key, value) in instance.dict_entries(source).unwrap_or_default() {
            // **借用 ⇒ 各留一份** ✓：结果字典持有自己的键、值引用 ✓。
            instance.retain(key);
            instance.retain(value);
            dict_put_owned(instance, merged, key, value)?;
        }
    }
    Ok(merged)
}

/// **键值对可迭代 ⇒ 逐对并入**（task-25 ① ✓）：`dict.update` 与 `dict |=` 的**同一处真相** ✓
///（`executor/protocol.rs::inplace_dict_merge` 的 ③ 分支直接调本函数 ✓）。
///
/// 文案照参照实测（3.14.4）：
/// - 源不可迭代 ⇒ `TypeError: '<类型>' object is not iterable` ✓（`d.update(5)` ✓）；
/// - 元素不可迭代 ⇒ `TypeError: object is not iterable` ✓（**不带类型名**；`d.update([1])` ✓）；
/// - 元素长度不是 2 ⇒ `ValueError: dictionary update sequence element #i has length n; 2 is required` ✓；
/// 错误之前**已并入的保留** ✓（逐对生效，与参照同 ✓）。
pub(crate) fn dict_update_sequence(
    instance: &Instance,
    mapping: NonNull<Header>,
    source: NonNull<Header>,
) -> Result<(), crate::ExecError> {
    let Some(items) = instance.iterable_items(source)? else {
        let name = instance.type_name(instance.type_of(source));
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("'{name}' object is not iterable"),
        ));
    };
    for (index, pair) in items.iter().enumerate() {
        let Some(parts) = instance.iterable_items(*pair)? else {
            // 参照这条**不带类型名**（实测 `d.update([1])` ⇒ `object is not iterable` ✓）。
            // 失败前把本函数手上的引用（本项起余下的项）归还 ✓。
            for leftover in &items[index..] {
                // SAFETY: 这些引用由 `iterable_items` 给出。
                unsafe { instance.release_object(leftover.as_ptr()) };
            }
            return Err(with_update_note(
                instance,
                instance.raise_builtin_error("TypeError", "object is not iterable"),
                index,
            ));
        };
        if parts.len() != 2 {
            for item in &parts {
                // SAFETY: 同上。
                unsafe { instance.release_object(item.as_ptr()) };
            }
            for leftover in &items[index..] {
                // SAFETY: 同上（本项 `pair` 也在其中 ✓）。
                unsafe { instance.release_object(leftover.as_ptr()) };
            }
            return Err(instance.raise_builtin_error(
                "ValueError",
                &format!(
                    "dictionary update sequence element #{index} has length {}; 2 is required",
                    parts.len()
                ),
            ));
        }
        // key／value 两份转交 ✓；本项集合那份（pair）随之归还 ✓。
        dict_put_owned(instance, mapping, parts[0], parts[1])?;
        // SAFETY: pair 那份由 `iterable_items` 给出。
        unsafe { instance.release_object(pair.as_ptr()) };
    }
    Ok(())
}
/// `setdefault(key[, default])`：有就返回**已有值** ✓（借来的引用要 `retain` ✓），没有就插入并返回默认 ✓。
pub(crate) fn dict_setdefault_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let mapping = bound_dict(instance, bound)?;
    let Some(key) = args.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "setdefault expected at least 1 argument, got 0",
        ));
    };
    reject_unhashable_key(instance, *key)?;
    // **按键的 `==` 协议找位置**（round 120）：见 `pop` 同一口径 ✓。
    if let Some(position) = dict_position_with_protocol(instance, mapping, *key)?.0 {
        // **按"槽位"取值，不要拿 `dict_entries()` 快照按槽位索引**（round 203 真 bug 修 ✗）：
        // `dict_position_with_protocol` 给的是**表里的槽位**（含 tombstone 语义）；`dict_entries()`
        // 给的是**活条目快照**（下标与槽位不是一回事 ✗）⇒ 先前 `entries[position]` 在"槽位 == 快照长度"
        // 时直接 panic（`test_collections` 实测：`index out of bounds: len is 54 but index is 54` ✗）。
        // SAFETY: mapping 由调用方保证是 dict 且存活。
        let object = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
        let (_, value) = object.entry(position).expect("刚查到位置必然在表里");
        return Ok(instance.retain(value));
    }
    // **引用账**（第 297 轮修真 bug）：返回值那一份要**自己 retain** ✓ ——
    // 先前 `Some(value)` 那条直接返回借来的实参 ✗ ⇒ 调用方释放结果时把**字典里那一份**也放掉了 ✗
    // ⇒ 列表／字典值在仍在字典里时就被释放 ✓（实测：`d.setdefault("k", [])` 之后 `d["k"]`
    // 当场撞隔离区"对已释放对象 incref" ✓；`Lib/enum.py` 的
    // `classdict.setdefault('_ignore_', []).append('_ignore_')` 正是这一手 ✓）。
    let default = match args.get(1) {
        Some(value) => instance.retain(*value),
        None => instance.retain(instance.singletons().none()),
    };
    instance.retain(*key);
    instance.retain(default);
    instance.dict_insert_raw(mapping, *key, default);
    Ok(default)
}
/// `pop(key[, default])`：摘掉一项并返回它的**值** ✓（键那份引用**归还引擎** ✓）。
pub(crate) fn dict_pop_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let mapping = bound_dict(instance, bound)?;
    let Some(key) = args.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "pop expected at least 1 argument, got 0",
        ));
    };
    // **不可哈希的键 ⇒ TypeError**（round 120）：`test_unhashable_key` 的 `d.pop(key)` ✓；
    // 先前直接落到 `KeyError` ✗。
    reject_unhashable_key(instance, *key)?;
    // **按键的 `==` 协议找位置**（round 120）：键 `__eq__` 抛异常要原样上抛 ✓
    //（`test_bad_key` 的 `d.pop(x2)` ✓）。
    if let Some(index) = dict_position_with_protocol(instance, mapping, *key)?.0 {
        // SAFETY: 上面刚确认是本实例的 dict。
        let object = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
        if let Some((removed_key, value)) = object.remove_at(index) {
            unsafe { instance.release_object(removed_key.as_ptr()) };
            return Ok(value);
        }
    }
    match args.get(1) {
        Some(default) => Ok(instance.retain(*default)),
        None => {
            // 参照：`KeyError` 的 `args` 就是那个键（不是空消息 ✓）。
            // SAFETY: key 是调用方保证存活的借用；异常构造添引用 ✓。
            unsafe { instance.incref_object(key.as_ptr()) };
            let exception = crate::executor::new_exception_with_args(
                instance,
                instance.hot_type(HotId::KeyError).expect("KeyError 已登记"),
                vec![*key],
            );
            Err(crate::executor::raise(instance, exception))
        }
    }
}
/// `copy()`（第 154 轮）：**浅拷贝** ✓（`dict_entries` 是**借用** ⇒ 每项 `retain` ✓ —— 第 145 轮的教训 ✓）。
pub(crate) fn dict_copy_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    if !args.is_empty() || !kwargs.is_empty() {
        // 参照：`d.copy(1)` ⇒ TypeError ✓（`test_copy` 的 assertRaises ✓）。
        return Err(instance.raise_builtin_error("TypeError", "copy() takes no arguments"));
    }
    let mapping = bound_dict(instance, bound)?;
    let copy = instance.new_dict();
    for (key, value) in instance.dict_entries(mapping).unwrap_or_default() {
        instance.retain(key);
        instance.retain(value);
        instance.dict_insert_raw(copy, key, value);
    }
    Ok(copy)
}
/// `clear()`（第 154 轮）：逐项摘掉并把两份引用**归还引擎** ✓。
pub(crate) fn dict_clear_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    if !args.is_empty() || !kwargs.is_empty() {
        // 参照：`d.clear(None)` ⇒ TypeError ✓（`test_clear` 的 assertRaises ✓）。
        return Err(instance.raise_builtin_error("TypeError", "clear() takes no arguments"));
    }
    let mapping = bound_dict(instance, bound)?;
    loop {
        // SAFETY: 绑定的是本实例的 dict。
        let object = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
        // **找第一个活条目**（round 156）：墓碑位上 `remove_at(0)` 会返回 `None` ⇒ 先前提前收手 ✗。
        let Some((position, _)) = object.next_live_entry(0) else {
            break;
        };
        match object.remove_at(position) {
            Some((key, value)) => unsafe {
                instance.release_object(key.as_ptr());
                instance.release_object(value.as_ptr());
            },
            None => break,
        }
    }
    Ok(instance.retain(instance.singletons().none()))
}
/// `popitem()`（第 154 轮）：本层按**插入顺序**存 ✓ ⇒ 给**最后**一项 ✓（参照 3.7+ 也是"最后一项" ✓）。
pub(crate) fn dict_popitem_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    if !args.is_empty() || !kwargs.is_empty() {
        return Err(instance.raise_builtin_error("TypeError", "popitem() takes no arguments"));
    }
    let mapping = bound_dict(instance, bound)?;
    let length = instance.dict_entries(mapping).map(|e| e.len()).unwrap_or(0);
    if length == 0 {
        return Err(instance.raise_builtin_error("KeyError", "popitem(): dictionary is empty"));
    }
    // SAFETY: 绑定的是本实例的 dict。
    let object = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
    // **最后一个活条目**（round 156）：`length - 1` 可能落在墓碑上 ✗。
    let Some((position, _)) = object.last_live_entry() else {
        return Err(instance.raise_builtin_error("KeyError", "'popitem(): dictionary is empty'"));
    };
    match object.remove_at(position) {
        Some((key, value)) => Ok(instance.new_tuple(vec![key, value])),
        None => Err(instance.raise_builtin_error("KeyError", "popitem(): dictionary is empty")),
    }
}
/// **按键取值**（本层口径 ✓）：`str` 走名字通道 ✓；其余键型走**值相等的线性比较** ✓
/// （与 `dict_setitem`／`dict_put_owned` 的 [`dict_position`] 同一处口径 ✓）。
///
/// 第 104 轮起这里只认 `str`／`int` ✗ ⇒ `d.get(None, default)`／tuple 键等永远返回默认值 ✗。
/// task-5 补通用分支的动因 ✓：`argparse` 的 `_registry_get` 把 **`None` 当键** 存
/// （`register('action', None, _StoreAction)` ✓）再 `.get(None)` 取 ✓ ⇒ 官方 `unittest` 卡在
/// `TypeError: None is not callable` ✗（`Lib/argparse.py:1546-1570` 两处 `_registry_get`）。
pub(crate) fn dict_lookup(
    instance: &Instance,
    mapping: NonNull<Header>,
    key: NonNull<Header>,
) -> Result<Option<NonNull<Header>>, crate::ExecError> {
    if let Some(name) = instance.text_of(key) {
        // **字符串快路**：只认"字典里存的也是 str" ✓；否则（存的键是用户对象／str 子类之外 ✓）
        // 落到下面的 `==` 语义查找 ✓（round 116：`test_str_nonstr` 的 `Key3` 键 ✓）。
        if let Some(found) = instance.dict_get(mapping, name) {
            return Ok(Some(found));
        }
    }
    // **通用键型**（`None`／tuple／用户对象…）：按 `==` 语义找位置，再取该位置的值 ✓
    //（`dict_lookup_key` 已含哈希索引 ＋ 不可哈希兜底 ✓）。
    // 返回的是字典**借用**的那一份 ✓（`dict_get_native` 出去前会自己 `retain` ✓）。
    // **按原始位置取条目**（round 156 真 bug 修 ✗）：`dict_entries` 是**过滤后**的列表（墓碑不在），
    // 它的下标不再是原始位置 ⇒ 必须用 `DictObject::entry(position)` ✓（`b.get(3)` 先前给 None ✓）。
    if let Some(position) = instance.dict_lookup_key_checked(mapping, key)? {
        // SAFETY: 调用方保证 mapping 是本实例的 dict。
        let dict = unsafe { &*mapping.as_ptr().cast::<crate::builtin_objects::DictObject>() };
        return Ok(dict.entry(position).map(|(_, value)| value));
    }
    // SAFETY: 同上。
    let dict = unsafe { &*mapping.as_ptr().cast::<crate::builtin_objects::DictObject>() };
    Ok(dict_position(instance, mapping, key)?.and_then(|position| dict.entry(position).map(|(_, value)| value)))
}
pub(crate) fn dict_get_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let mapping = bound_dict(instance, bound)?;
    if args.len() > 2 {
        // 参照：`d.get(None, None, None)` ⇒ TypeError ✓（`test_get` 的 assertRaises ✓）。
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("get expected at most 2 arguments, got {}", args.len()),
        ));
    }
    if !_kwargs.is_empty() {
        return Err(instance.raise_builtin_error("TypeError", "get() takes no keyword arguments"));
    }
    let Some(key) = args.first() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "get expected at least 1 argument, got 0",
        ));
    };
    reject_unhashable_key(instance, *key)?;
    if let Some(found) = dict_lookup(instance, mapping, *key)? {
        // **借来的引用要还一份**（第 145 轮：`dict_get`／`dict_entries` 都是**借用** ✓；
        //   不 retain ⇒ 调用方释放后 double free ✗ —— 这一族在第 131 轮的 `type()` 上已经栽过 ✓）。
        return Ok(instance.retain(found));
    }
    match args.get(1) {
        Some(default) => Ok(instance.retain(*default)),
        None => Ok(instance.retain(instance.singletons().none())),
    }
}
pub(crate) fn dict_keys_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    // 参照：`d.keys(None)` ⇒ TypeError ✓（`test_keys` 的 assertRaises ✓）。
    if !args.is_empty() || !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "keys() takes no arguments",
        ));
    }
    let mapping = bound_dict(instance, bound)?;
    // **真视图**（round 115）：先前交 `list` ✗ ⇒ `d.keys() | {...}` 等全部 TypeError ✗。
    crate::builtin::dict_views::make_view(instance, mapping, 0)
}
pub(crate) fn dict_values_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    // 参照：`d.keys(None)` ⇒ TypeError ✓（`test_keys` 的 assertRaises ✓）。
    if !args.is_empty() || !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "values() takes no arguments",
        ));
    }
    let mapping = bound_dict(instance, bound)?;
    crate::builtin::dict_views::make_view(instance, mapping, 2)
}
pub(crate) fn dict_items_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    // 参照：`d.keys(None)` ⇒ TypeError ✓（`test_keys` 的 assertRaises ✓）。
    if !args.is_empty() || !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "items() takes no arguments",
        ));
    }
    let mapping = bound_dict(instance, bound)?;
    crate::builtin::dict_views::make_view(instance, mapping, 1)
}
