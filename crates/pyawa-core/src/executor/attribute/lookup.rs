// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `attribute_lookup` 的**特殊名字**分支（①.0～③ 的类型级 dunder；从原函数原样搬来）。
///
/// 返回 `Ok(None)` ⇒ 这些特殊名字都不命中，调用方继续走一般属性通道；`Err` 原样上抛。
pub(crate) fn attribute_lookup_specials(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Result<Option<Attribute>, ExecError> {
    // **类型对象的 `__text_signature__`**（round 86）：参照里 `object.__text_signature__` 是 `"()"`
    // —— `inspect.signature` 对"无自定义 `__init__/__new__` 的类"走 `sigcls.from_callable(object)`
    // 递归，靠它终止 ✓。其它类**不继承**它（参照实测 `dict.__text_signature__` 是 `None` ✓）：
    // 这里只对**恰是 `object` 的类型**给 `"()"`，其余类型给 `None` ✓（不再写进 `object` 命名空间，
    // 否则会被 MRO 继承 ✗）。
    if name == "__text_signature__" && instance.is_type_object(object) {
        if let Some(signature) = instance.type_text_signature(object) {
            return Ok(Some(Attribute::Owned(instance.new_str(signature))));
        }
        let is_object = instance.hot_type(HotId::Object)
            .is_some_and(|object_type| object_type.cast::<Header>() == object);
        return Ok(Some(if is_object {
            Attribute::Owned(instance.new_str("()"))
        } else {
            Attribute::Owned(instance.new_none())
        }));
    }

    let object_type = unsafe { object.as_ref() }.ty();
    if name == "__annotations__" && object_type == instance.hot_type(HotId::Function).expect("function 已登记") {
        return crate::builtin::function::function_annotations(instance, object.as_ptr())
            .map(Attribute::Owned).map(Some);
    }
    // ①.0.5 **内建类型的严格子类：自有字典优先于"继承来的" `getattr` 槽** ✓（第 271 轮 ✓，一处真相 ✓）：
    // `class D(dict)` 的 `D.__setitem__` 在**子类类型字典** ✓，而 `dict` 的 `getattr` 槽被继承 ✗
    // ⇒ 先前①先跑 ⇒ 实例拿到**基类 native** ✗（第 269 轮实测：`<bound method builtin_function_or_method of {}>` ✗，
    // 参照 `<bound method D.__setitem__ of {}>` ✓）。同一根卡住 `Lib/enum.py` 的 `EnumDict.__setitem__` ✗。
    //
    // **只对内建类型的严格子类生效** ✓（第 270 轮那一版放太宽 ✗ ⇒ 被 ③ `the_corpus_has_no_new_divergences`
    // 拦下 ✗）：普通类**一律走原路** ✓，既有 dunder 语义不受影响 ✓。
    if !instance.is_type_object(object) {
        // **哪个内建基类**（同一个循环里记下来 ✓ —— round 209 修 ✗：先前只判 `owner == object_type`
        // ⇒ **中间层 Python 类的覆盖**（`class MyCounter(Counter)` 的 `Counter.update`）被漏掉 ✗
        // ⇒ 落到下面"继承来的 `getattr` 槽"（`dict.update` native）✗ ⇒ `m.update(None)` 报
        // `TypeError: 'NoneType' object is not iterable` ✓）。
        let mut builtin_base: Option<NonNull<crate::TypeObject>> = None;
        if !crate::diag::flag_site!("PYAWA_NO_BUILTIN_FAMILY") {
            // **按类型指针比较**（round 246 性能）：先前对 12 个内建名逐个 `type_named`
            // ⇒ 每次属性读都付 12 次 SipHash 名字查表 ✗（实测 `attribute_read` 档的大头之一）。
            // 仍**如实**保留 `PYAWA_NO_BUILTIN_FAMILY` 这个诊断开关的语义 ✓。
            for id in [
                HotId::Dict, HotId::List, HotId::Tuple, HotId::Set, HotId::FrozenSet,
                HotId::Deque, HotId::Int, HotId::Str, HotId::Float, HotId::Bytes,
                HotId::ByteArray, HotId::Bool,
            ] {
                if let Some(base) = instance.hot_type(id) {
                    if object_type != base && instance.is_subtype(object_type, base) {
                        builtin_base = Some(base);
                        break;
                    }
                }
            }
        }
        if let Some(base) = builtin_base {
            if let Some((owner, value)) = instance.type_lookup_owner(object_type, name) {
                // **自身或"内建基类之上的中间层"都算**（后者是本轮修的格 ✓）；纯内建基类那层
                // （`dict.update` 这种）留给下面的 `getattr` 槽（走快路 ✓、语义相同 ✓）。
                if owner == object_type || owner != base {
                    let value_type = unsafe { value.as_ref() }.ty();
                    let callable_like = Some(value_type) == instance.hot_type(HotId::Function)
                        || Some(value_type) == instance.hot_type(HotId::BuiltinFunctionOrMethod);
                    if callable_like {
                        return Ok(Attribute::Method {
                            function: value,
                            this: object,
                        }).map(Some);
                    }
                    // **非可调用值别在这里挡路** ✗（task-14 真 bug 修 ✓）：**数据描述符**（`property` ✓ ——
                    // `namedtuple` 的字段就是它 ✓）要落到下面的 `__get__` 分支 ✓；先前直接 `Owned(原样)`
                    // 交回 ✗ ⇒ 实测 `Point(1,2).x` 给 `<property object at …>` ✗（参照给 `1` ✓）。
                    // 普通值落到主路（③ 类型字典沿 MRO ✓）也是**同一份** ✓，语义不变 ✓。
                }
            }
        }
    }

    // SAFETY: object_type 由注册表持有。
    if let Some(slot) = unsafe { object_type.as_ref() }.slots().getattr {
        // SAFETY: 槽位由类型提供，契约见 `GetAttrFn`。
        if let Some(found) = unsafe { slot(object.as_ptr(), name, instance) } {
            return Ok(Attribute::Owned(found)).map(Some);
        }
    }

    // ①.1 **`super` 的查表** ✓（第 233 轮）：在 `type(__self__)` 的 MRO 上、**跳过定义类**之后找 ✓
    //（`ABCMeta.__new__` 里的 `super().__new__(…)` 正是这一支 ✓）。
    // **注意**：这里要与**类型对象**比 ✗ —— `builtin_type(instance, …)` 取的是**命名空间**里那个名字 ✓，
    // 而 `super` 这个名字**绑的是 native** ✓ ⇒ 拿它比会**永远不等** ✗（本轮实测踩到 ✓）。
    if Some(object_type) == instance.hot_type(HotId::Super) {
        if let Some(found) = super_lookup(instance, object, name)? {
            return Ok(found).map(Some);
        }
    }

    // ①.1.5 **元类 MRO 上的数据描述符优先于类自身的字典** ✓（第 411 轮，task-22 G6 ✓）：
    // 参照 `type.__getattribute__` 的顺序是「元类 MRO 的**数据描述符** → 类 MRO → 元类 MRO 的
    // 普通属性」✓。真 `enum.py` 的 `EnumType.__members__` 是元类上的 **`property`**（数据描述符）✓
    // ⇒ `Color.__members__` 必须调 `__get__(None, Color)` ✓；先前这里直接落到类自己的 MRO ✗、
    // 最后在"元类层"把 **property 对象本身**交出去 ✗ ⇒ `http` 一族全卡在
    // `'property' object has no attribute 'keys'` ✓（最小复现 `enum_overlay_probe` ✓）。
    if instance.is_type_object(object) {
        let metaclass = instance.type_of(object);
        if let Some(found) = instance.type_lookup(metaclass, name) {
            // SAFETY: found 由类型字典持有。
            let found_ty = unsafe { found.as_ref() }.ty();
            // **数据描述符**＝有 `__set__`／`__delete__`，另外 `property` 在本层是特例
            // （它的 `__set__` 方法面还没挂 ✗，但参照里它就是数据描述符 ✓）。
            let data_descriptor = instance.type_lookup(found_ty, "__set__").is_some()
                || instance.type_lookup(found_ty, "__delete__").is_some()
                || Some(found_ty) == instance.hot_type(HotId::Property);
            if data_descriptor {
                if let Some(get) = instance.type_lookup(found_ty, "__get__") {
                    // 参照 `type_getattro`：元类数据描述符的调用是
                    // `descr.__get__(类本身, 元类)` ✓（`obj` **不是** `None` ✗ ——
                    // `C.members` 给的是 `fget(C)` 的结果 ✓）。
                    instance.retain(object);
                    let metaclass_object = metaclass.cast::<Header>();
                    instance.retain(metaclass_object);
                    let result = crate::executor::call_callable(
                        instance,
                        get,
                        Some(found),
                        vec![object, metaclass_object],
                        Vec::new(),
                        0,
                    )?;
                    return Ok(Attribute::Value(result)).map(Some);
                }
            }
        }
    }
    // ①.2 **类型对象的 `__name__`／`__qualname__`**（第 133 轮）：参照里 `X.__name__` 是 `"X"` ✓
    //   （`_bootstrap.py` 的 `_object_name` 就用它 ✓）。函数对象那半边早有（`function_getattr` ✓）。
    // **`type.__mro__`** ✓（第 244 轮）：参照里它是 **tuple** ✓（`EnumType` 建类时要读它 ✓）。
    // MRO 在**类型注册时**就算好并存在类型对象里（`instance/registry.rs` 的 `set_bases` ✓）
    // ⇒ 这里只是把它取出来做成元组 ✓（**不要**用 `builtin_types.rs` 的静态 `mro` ✗，那是内建表 ✓）。
    if name == "__mro__" && instance.is_type_object(object) {
        // **每项 retain 一份** ✓（第 722 轮真 bug 修 ✗）：`new_tuple` **吃掉**每项的引用 ✓，
        // 而 `mro()` 给的是**注册表的借用** ✗ ⇒ 先前交出去的是"不属于元组的那一份" ✗
        // ⇒ 元组释放时 `tuple_clear` 多减一次 ✗（实测：`x in cls.__mro__` 触发
        // **"对已释放对象 decref"** ✓ —— ABC 的 `__subclasscheck__` 正是这么读的 ✓）。
        let items: Vec<NonNull<Header>> = unsafe { object.cast::<crate::TypeObject>().as_ref() }
            .mro()
            .into_iter()
            .map(|base| instance.retain(base.cast::<Header>()))
            .collect();
        return Ok(Attribute::Owned(instance.new_tuple(items))).map(Some);
    }
    // **`__annotations__`** ✓（task-20 ✓）：**3.14 口径** —— 自有就给 ✓、没有就**建空 `dict` 并缓存** ✓。
    // 两条路 ✓：**类对象**（`C.__annotations__` ✓；`annotationlib` 另走
    // `type.__dict__["__annotations__"].__get__` ✓，见 `install_annotations_descriptor` ✓）与
    // **模块对象** ✓（`annotationlib` 也读模块的 ✓）。口径在 `Instance::annotations_of` **一处** ✓。
    // **`C.__annotate__`** ✓（task-21）：类命名空间里存的是 **`__annotate_func__`** ✓（与参照一致 ✓）
    // ⇒ 名字是 `__annotate__` 时把它取出来交出去 ✓（`C.__dict__` 里**不**改名 ✓）。
    if name == "__annotate__" && instance.is_type_object(object) {
        if let Some(namespace) = instance.type_namespace(object) {
            if let Some(value) = instance.dict_get(namespace, "__annotate_func__") {
                return Ok(Attribute::Owned(instance.retain(value))).map(Some);
            }
        }
    }
    if name == "__annotations__" {
        if let Some(value) = instance.annotations_of(object) {
            return Ok(Attribute::Owned(value)).map(Some);
        }
    }
    // **`type.__bases__`** ✓（第 722 轮）：参照里是**直接基类的 tuple** ✓ ——
    // `Lib/abc.py:171` 的 `for scls in cls.__bases__` 与 `Lib/email/_policybase.py:110/113`
    // 的 `cls.__bases__[0]` 都要它 ✗ ⇒ 先前 `'ABCMeta' object has no attribute '__bases__'`
    // 把 `email._policybase` 那一族（message／parser／policy／mime.* 十来个 ✓）压在下面 ✓。
    if name == "__bases__" && instance.is_type_object(object) {
        // SAFETY: 刚判过它是类型对象，且由注册表持有。**每项 retain 一份** ✓（同 `__mro__` ✓）。
        let items: Vec<NonNull<Header>> = unsafe { object.cast::<crate::TypeObject>().as_ref() }
            .bases()
            .into_iter()
            .map(|base| instance.retain(base.cast::<Header>()))
            .collect();
        return Ok(Attribute::Owned(instance.new_tuple(items))).map(Some);
    }
    // **`__class__`**（第 332 轮；round 74 真 bug 修 ✗）：类型对象的 `__class__` 是它的
    // **元类型** ✓（`class Meta(type)` 的 `C.__class__ is Meta` ✓ —— 先前一律给 `type` ✗ ⇒
    // 自定义元类的类全都答错；`test_metaclass` 的 doctest `C.__class__ is M` 实测 False ✗）。
    // 普通类（元类型恰是 `type`）结果与旧行为相同 ✓（`enum.py` 的 `_find_new_` 照旧 ✓）。
    if name == "__class__" && instance.is_type_object(object) {
        // SAFETY: object 是存活对象，元类型由注册表持有 ✓。
        let metaclass = unsafe { object.as_ref() }.ty().cast::<Header>();
        // `Owned` 契约是新引用 ⇒ 自己那份 retain ✓。
        // SAFETY: 同上。
        unsafe { instance.incref_object(metaclass.as_ptr()) };
        return Ok(Attribute::Owned(metaclass)).map(Some);
    }
    // **实例的 `__class__`** ✓（第 722 轮）：参照里 `obj.__class__` 就是 `type(obj)` ✓ ——
    // `Lib/email/policy.py` 的 `default = EmailPolicy()` 一族在**导入期**就读它 ✗
    //（先前只接了**类型对象**那半边 ✗ ⇒ `'EmailPolicy' object has no attribute '__class__'` ✓）。
    if name == "__class__" {
        // SAFETY: object 是存活对象。
        let class = unsafe { object.as_ref() }.ty();
        // `Owned` 的契约是**新引用** ✓ ⇒ 自己那份要还（先前漏了 ⇒ 实测
        // `对已释放对象 decref：类型 ABCMeta` ✗ —— `email.policy` 导入期踩到 ✓）。
        // SAFETY: 类型对象刚判过存活 ✓。
        unsafe { instance.incref_object(class.cast::<Header>().as_ptr()) };
        return Ok(Attribute::Owned(class.cast::<Header>())).map(Some);
    }
    if (name == "__name__" || name == "__qualname__") && instance.is_type_object(object) {
        // **task-13 #c/#d**：`__qualname__` 不能再回 `TypeObject.name` ✗ —— 编译器按定义处作用域
        // 把**真限定名**写进了类命名空间（`N2.D`／`outer.<locals>.K`），读法却一直只取注册名
        // ⇒ 嵌套类/函数内类的 `__qualname__` 恒错。`__name__` 同口径（用户可写 `C.__name__`，
        // 本层写入口写命名空间）。两处**一处真相**：`Instance::type_name_value`／
        // `type_qualname_value`（`type.__dict__['__name__'/'__qualname__']` 的 `__get__` 也用它 ✓）。
        let text = if name == "__name__" {
            instance.type_name_value(object)
        } else {
            instance.type_qualname_value(object)
        };
        return Ok(Attribute::Owned(instance.new_str(&text))).map(Some);
    }
    // **内建类型的 `__module__`**（第 310 轮）：`object.__module__` 参照给 `'builtins'` ✓ ——
    // 用户类的 `__module__` 由类体自己写进命名空间 ✓（走上面那条通用查找 ✓），内建类型没有 ✗
    // ⇒ 在这里兜底 ✓（**只兜类型对象** ✗：实例上 `(1).__module__` 参照是 `AttributeError` ✓）；
    // 实例那条由"查它自己的类"自然覆盖 ✓（`Lib/collections/__init__.py` 那一族 **31** 个模块卡在这 ✓）。
    // **`type.__flags__`**（round 226）：参照里类对象有 `__flags__`（`tp_flags` 的整数 ✓）——
    // `collections.abc.Sequence.__flags__`／`Mapping.__flags__` 各带一个"序列／映射"标记位 ✓
    // （`Sequence.__flags__ | Mapping.__flags__` 就是"同时当序列和映射" ✗，参照的 ABCMeta 会拒 ✓）。
    // `Py_TPFLAGS_SEQUENCE` ＝ `1<<5`、`Py_TPFLAGS_MAPPING` ＝ `1<<6`、`Py_TPFLAGS_HEAPTYPE` ＝ `1<<9` ✓
    // （`test_collections.TestCollectionABCs.test_illegal_patma_flags` ✓）。
    if name == "__flags__" && instance.is_type_object(object) {
        let mut flags: u64 = 1 << 9;
        // SAFETY: 刚判过它是类型对象、由注册表持有。
        let ty = unsafe { &*object.as_ptr().cast::<crate::TypeObject>() };
        for base in ty.mro() {
            // SAFETY: MRO 条目由注册表持有、存活。
            let base_name = unsafe { base.as_ref() }.name();
            if matches!(
                base_name,
                "Sequence"
                    | "MutableSequence"
                    | "ByteString"
                    | "Collection"
                    | "Iterable"
                    | "Iterator"
                    | "Reversible"
                    | "Container"
                    | "Sized"
                    | "Hashable"
                    | "Set"
                    | "MutableSet"
                    | "Callable"
                    | "Awaitable"
                    | "Coroutine"
                    | "AsyncIterable"
                    | "AsyncIterator"
                    | "AsyncGenerator"
            ) {
                flags |= 1 << 5;
            }
            if matches!(base_name, "Mapping" | "MutableMapping") {
                flags |= 1 << 6;
            }
        }
        return Ok(Attribute::Owned(instance.new_int(flags as i64))).map(Some);
    }
    if name == "__module__" && instance.is_type_object(object) {
        // 类型字典里自己写了就用它 ✓（用户类 ✓）；否则给 `builtins` ✓。
        // 口径（`str` 与"别的对象"如模块对象都收、描述符值挡掉）在
        // **`Instance::type_module_value` 一处** ✓（task-13 #d：`type.__dict__['__module__']`
        // 的 `__get__` 与这条属性读法共用它 ✓）。
        if let Some(own) = instance.type_module_value(object) {
            return Ok(Attribute::Owned(own)).map(Some);
        }
        return Ok(Attribute::Owned(instance.new_str("builtins"))).map(Some);
    }
    // ①.5 **`__dict__`**（实测：实例上它就是**那个字典本身**——同一个对象、透过它加属性立刻可见；
    // 没有实例字典的类型则落到最后那条 `AttributeError`，实测形如
    // `'S' object has no attribute '__dict__'`）。
    if name == "__dict__" {
        // **类型对象的 `__dict__`** ✓（第 181 轮，内建类型化 A）：用户类与内建类型都该有 ✓ ——
        //   `types.py` 的 `type(type.__dict__)`／`dict.__dict__['fromkeys']` 正是靠它 ✓。
        //   CPython 给的是 **mappingproxy** ✓，本层给**那个命名空间本身** ✗ ⇒ **已登记的偏差** ✓。
        // **用类型表里的 `type`** ✓（`builtin_type` 取的是**命名空间**里那个名字 ✗ —— 它可能是 native ✗）。
        let object_is_type = Some(unsafe { object.as_ref() }.ty()) == instance.hot_type(HotId::Type);
        if object_is_type {
            // 命名空间字典的**惰性挂载**在 [`crate::Instance::type_namespace`]（**一处真相** ✓）。
            if let Some(namespace) = instance.type_namespace(object) {
                // **参照给的是 `mappingproxy` 只读视图**（round 112 真 bug 修 ✗）：先前直接交
                // 命名空间 dict ✗ ⇒ `types.MappingProxyType = type(type.__dict__)` 得到 **dict** ✗
                // ⇒ `pprint._dispatch` 的 `mappingproxy.__repr__` 覆盖 `dict.__repr__` 的条目 ✗
                // ⇒ 每个 dict 的打印都走 mappingproxy 分支 ⇒ 无限递归（`test_pprint` ✓）。
                if let Some(proxy) = instance.mappingproxy_of(namespace) {
                    return Ok(Attribute::Owned(proxy)).map(Some);
                }
                // SAFETY: namespace 是存活对象；类型自己持一份，这里给调用方**再加一份** ✓。
                unsafe { instance.incref_object(namespace.as_ptr()) };
                return Ok(Attribute::Owned(namespace)).map(Some);
            }
        }
        if let Some(mapping) = mounted_instance_dict(instance, object) {
            // SAFETY: mapping 是存活对象，这里新增一份交给调用方。
            unsafe { instance.incref_object(mapping.as_ptr()) };
            return Ok(Attribute::Owned(mapping)).map(Some);
        }
        // **内联属性对象**（`AttributeObject` 载荷：`types.SimpleNamespace`／用户类实例 ✓）：
        // `__dict__` 就是那份属性字典本身 ✓（round 113：`pprint._pprint_simplenamespace` 用
        // `object.__dict__.items()` 取字段 ✗ ⇒ 先前给空 ⇒ `namespace()` ✗）。
        if let Some(attributes) = instance_attributes(instance, object) {
            // SAFETY: attributes 是存活对象，这里新增一份交给调用方。
            unsafe { instance.incref_object(attributes.as_ptr()) };
            return Ok(Attribute::Owned(attributes)).map(Some);
        }
    }

    // ② 实例字典
    Ok(None)
}
