// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **不带类关键字**的那条旧口径（stdlib 装配用它 ✓ —— 那些都是内建类型的类体 ✓，没有类关键字 ✓）。
pub fn build_class_from_parts(
    instance: &Instance,
    name: String,
    bases: Vec<NonNull<Header>>,
    namespace: NonNull<Header>,
    requested_metaclass: Option<NonNull<TypeObject>>,
) -> Result<NonNull<Header>, ExecError> {
    build_class_from_parts_with_keywords(
        instance,
        name,
        bases,
        namespace,
        requested_metaclass,
        &[],
    )
}

/// **带类关键字**的建类核心（`__build_class__`／`type.__new__` 两条真路用它 ✓）：
/// `class_keywords`（去掉 `metaclass` 之后 ✓）转交 `__init_subclass__(**kwds)` ✓。
/// **把 `__classdictcell__` 从类命名空间里摘掉**（round 120，照参照 `type_new`）：本层类体收尾会把
/// `__classdict__` cell 挂进命名空间，而 cell 的载荷就是命名空间本身 ⇒ `dict ↔ cell` 自环 ✓。
/// 参照在 `type.__new__` 里 pop（`C.__dict__` 里看不到它 ✓）；这里同口径，**顺带释放字典交出的那份** ✓。
pub(crate) fn pop_classdictcell(
    instance: &Instance,
    namespace: NonNull<Header>,
) -> Result<(), crate::ExecError> {
    let key = instance.new_str("__classdictcell__");
    let outcome = instance.dict_remove_key(namespace, key);
    // SAFETY: key 是上面刚造的新引用，`dict_remove_key` 借用查找、不接手（错误路径也要还）。
    unsafe { instance.release_object(key.as_ptr()) };
    outcome?;
    Ok(())
}

pub fn build_class_from_parts_with_keywords(
    instance: &Instance,
    name: String,
    bases: Vec<NonNull<Header>>,
    namespace: NonNull<Header>,
    requested_metaclass: Option<NonNull<TypeObject>>,
    // **类关键字**（去掉 `metaclass` 之后 ✓）：转交 `__init_subclass__(**kwds)` ✓
    // （task-24 尾件 ✓：`class X(_Final, _root=True)` 的 `_root` ✓ —— `Lib/typing.py:498` ✓）。
    class_keywords: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    // **`__abc_tpflags__` 的合法性**（round 226）：参照的 ABCMeta 在类创建时校验这个类属性 ——
    // 同时声明"序列"（`1<<5`）和"映射"（`1<<6`）⇒ `TypeError: a class cannot be both a mapping
    // and a sequence` ✓。本层 ABCMeta 是 `_py_abc`（纯 Python）⇒ 没有这道校验 ✗ ⇒ 这里补 ✓
    //（`test_collections.TestCollectionABCs.test_illegal_patma_flags` 的
    // `class Both(Collection): __abc_tpflags__ = Sequence.__flags__ | Mapping.__flags__` ✓）。
    if let Some(tpflags) = instance.dict_get(namespace, "__abc_tpflags__") {
        if let Some(value) = instance.int_of(tpflags) {
            if let Some(value) = value.to_i64() {
                if value & (1 << 5) != 0 && value & (1 << 6) != 0 {
                    return Err(instance.raise_builtin_error(
                        "TypeError",
                        "a class cannot be both a mapping and a sequence",
                    ));
                }
            }
        }
    }
    // ---- 基类与布局（`OM-14`／`AB-37`／`AB-58`）----
    //
    // 顺序有意如此：**布局要先定下来**，类型对象才能按正确的 `instance_size` 与槽位建出来。
    //
    // **PEP 560：非类型基类先走 `__mro_entries__`** ✓（task-20 第 2 轮 ✓）：`class T(Mapping[str, str])`
    // 的 `Mapping[str, str]` 是 `types.GenericAlias` ✓ —— 参照靠 `__mro_entries__(bases)` 换成真正的基类 ✓；
    // 先前直接报 `bases must be types` ✗（`Lib/_colorize.py:115` 正是这个形状 ✓）。
    let (resolved_bases, used_mro_entries) = resolve_bases(instance, &bases)?;
    let mut resolved_bases = resolved_bases;
    // **`__orig_bases__`** ✓（task-24 步② 前置 ✓）：凡有基类走了 `__mro_entries__`（`Generic[T]` 那一族 ✓），
    // 照参照把**原始基类**记进类命名空间 ✓ —— `Generic.__init_subclass__` 靠它收 `__parameters__` ✓。
    if used_mro_entries {
        let original: Vec<NonNull<Header>> = bases
            .iter()
            .map(|base| instance.retain(*base))
            .collect();
        let original = instance.new_tuple(original);
        instance.dict_set(namespace, "__orig_bases__", original);
        instance.release(original);
    }
    let bases = core::mem::take(&mut resolved_bases);
    let mut base_types: Vec<NonNull<TypeObject>> = Vec::new();
    // **本类最终用的元类型** ✓（第 231 轮）：先给默认 ✓，再按"**最派生**"取 ✓（参照的 OM-13 口径 ✓）。
    // （先前那次"设了元类型就段错误" ✗ 的**真因**是 `is_type_object` 的判据太严 ✓，**不是**传播本身 ✓ →
    //  修好判据后传播可以照装 ✓。）
    let mut effective_metaclass = instance.metatype();
    for base in &bases {
        // SAFETY: base 由调用方保证存活。
        let base_type = unsafe { base.as_ref() }.ty();
        // **放宽到"元类型是 `type` 的子类"** ✓（第 231 轮真 bug 修复 ✗）：先前只认"恰为 `type`" ✗
        // ⇒ 一旦**继承**一个用 `metaclass=ABCMeta` 建的类（`_collections_abc.py` 里比比皆是 ✓）
        // 就报 `bases must be types` ✗。参照允许基类的元类型是 `type` 的**子类** ✓。
        if !instance.is_subtype(base_type, instance.metatype()) {
            // **带上那个基类的类型与 repr** ✓（第 231 轮）：不然只有一句"bases must be types" ✗，定位全靠猜 ✓。
            let what = format!(
                "bases must be types（基类 {} 值 {}）",
                instance.type_name(instance.type_of(*base)),
                instance
                    .object_repr(*base)
                    .unwrap_or_else(|_| "<读不出>".to_owned())
            );
            return Err(raise_builtin(instance, "TypeError", &what));
        }
        // **最派生** ✓：若这个基类的元类型比当前的更派生 ⇒ 换成它 ✓。
        if base_type != effective_metaclass && instance.is_subtype(base_type, effective_metaclass) {
            effective_metaclass = base_type;
        }
        // SAFETY: base_type 由注册表持有。
        // 注意：`base_type` 是**基类自己的类型**（即元类型 `type`）——要查的是**基类本身**
        // SAFETY: base 是存活对象，且上面确认过它是类型对象。
        let info = unsafe { &*base.as_ptr().cast::<TypeObject>() };
        // **`AB-37`**：`PA_TYPE_FINAL` 的类型不可作基类（消息照参照实现）
        if info.is_final() {
            let message = format!("type '{}' is not an acceptable base type", info.name());
            return Err(raise_builtin(instance, "TypeError", &message));
        }
        base_types.push(base.cast::<TypeObject>());
    }
    if base_types.is_empty() {
        base_types.push(instance.hot_type(HotId::Object).expect("object 已登记"));
    }
    // 冗余基类去掉（`class X(Sub, Base)` 合法；`Base` 已被 `Sub` 覆盖）
    let mut pruned: Vec<NonNull<TypeObject>> = Vec::new();
    for (index, candidate) in base_types.iter().enumerate() {
        let redundant = base_types.iter().enumerate().any(|(other, base)| {
            other != index && {
                // SAFETY: 两者都由注册表持有。
                instance.is_subtype(*base, *candidate)
            }
        });
        if !redundant {
            pruned.push(*candidate);
        }
    }
    // **`AB-58`**：定长宿主布局只能有一个（参照实现：`multiple bases have instance lay-out conflict`）
    let mut host_base: Option<NonNull<TypeObject>> = None;
    let mut layout_conflict = false;
    for base in &pruned {
        // SAFETY: base 由注册表持有。
        if unsafe { base.as_ref() }.is_host_layout() {
            if host_base.is_some() {
                layout_conflict = true;
                break;
            }
            host_base = Some(*base);
        }
    }
    if layout_conflict {
        return Err(raise_builtin(
            instance,
            "TypeError",
            "multiple bases have instance lay-out conflict",
        ));
    }

    // 建类型：名字要 `&'static str`（`TypeObject::name` 的临时形态）——
    // 这里把名字**泄漏**成静态串（每建一个类泄漏一次，`TS-43` 的最终形态是 `str` 对象）
    let static_name: &'static str = Box::leak(name.clone().into_boxed_str());
    // **VM 内建里"带布局"的基类**（第 99 轮真 bug 修 ✗）：`class D(dict)` 这种**必须**沿用
    // `DictObject` 的布局与 `dict_new` ✓ —— 否则落到通用 `AttributeObject` 布局 ✗
    // ⇒ 实例根本不是 `DictObject` ✓ ⇒ 按它读"长度／容量／指针"读到的是那块内存里别的东西
    // （ASCII 怪数字 ✓）⇒ 上限榜 `-6`（SIGABRT）族 **116** 个模块 ✓
    //（`Lib/enum.py` 的 `EnumDict(dict)` 正是这个形态 ✓）。
    // 本轮先纳入 **`dict`**（族里最大的那一支 ✓）；`list`／`tuple`／`set` 照同一判据随后补 ✓。
    // 判据：这个基类**自带 `new` 槽**（⇒ 它的载荷由它自己建 ✓），且属于"有布局的内建"一族 ✓。
    // 第 99 轮先纳 `dict` ✓（`Lib/enum.py` 的 `EnumDict` ✓）；第 104 轮把 `list`／`tuple`／`set`／
    // `deque` 照**同一判据**一并纳入 ✓ —— 子类实例化要沿用基类的载荷 ✓。
    let builtin_layout_base = if host_base.is_none() {
        // **第 263 轮扩表** ✓：`int`／`str`／`float`／`bytes`／`bytearray` 也照同一判据纳入 ✓ ——
        // 先前只列容器族 ✗ ⇒ `class I(int)` 落到通用布局 ✗ ⇒ `I(5)` 报 `I() takes no arguments` ✗
        //（参照给 `5` ✓）。纳入后子类实例沿用基类载荷 ✓，`int.__new__(I, 5)` 也能给出正确形状 ✓。
        [
            "dict", "list", "tuple", "set", "frozenset", "deque", "int", "str", "float", "bytes",
            "bytearray", "bool",
            // **描述符三族**（`P3-17` 追加 ✓）：`class abstractclassmethod(classmethod)`／
            // `abstractstaticmethod(staticmethod)`／`abstractproperty(property)`（`Lib/abc.py` ✓）
            // 必须**沿用基类布局** ✓ —— 否则子类落到通用 `AttributeObject` 布局 ✗ ⇒ 载荷里没有
            // 被包的函数／fget ✗ ⇒ 描述符 `__get__`／`__set__` 读不到东西（实测：强转读到 NULL ⇒ abort ✗）。
            // 与上面容器／数值族同一判据（基类自带 `new` 槽 ✓）；行为同 `class D(dict)` ✓。
            "classmethod", "staticmethod", "property",
            // **异常族**（task-46）：`class E(ValueError)` 必须沿用 `ExceptionObject` 布局 ✓
            // —— 否则落到通用 `AttributeObject` 布局 ✗ ⇒ 载荷里没有 `args`／`__cause__`／
            // `__traceback__`，`with_traceback`／`str(e)` 全断 ✗（实测 `E("x")` ⇒
            // `<__main__.E object at 0x…>`／`AttributeError: 'E' object has no attribute 'args'` ✗）。
            // 判据同容器族：基类自带 `new` 槽（`exception_new` ✓）且是 `BaseException` 的子类 ✓。
            "BaseException",
            // **`weakref`**（task-7）：`class KeyedRef(weakref.ref)` 必须**沿用 `WeakRefObject`
            // 载荷** ✓ —— 否则目标根本没处存（`ref.__new__(type, ob, cb)` 当时落到
            // `object.__new__` ⇒ 通用 `AttributeObject` ✗），而 `weakref_call` 按基类载荷读目标 ✓
            // ⇒ 强调会读到别人的字段（实测 `null pointer dereference` abort ✗）。
            // 动因：`Lib/importlib/_bootstrap.py` 的 `_WeakValueDictionary` 嵌套 `KeyedRef` ✓。
            "weakref",
            // **`types.SimpleNamespace`**（round 113）：`class AdvancedNamespace(types.SimpleNamespace)`
            // 必须沿用 `AttributeObject` 布局与 `namespace_new`／`repr` 槽 ✓（否则子类落通用布局 ✗ ⇒
            // `AdvancedNamespace(...)` 收不到关键字、repr 变成 `<AdvancedNamespace object …>` ✗）。
            "SimpleNamespace",
        ]
            .iter()
            .find_map(|name| {
                let family = instance.type_named(name)?;
                pruned.iter().copied().find(|base| {
                    // SAFETY: base 由注册表持有。
                    instance.is_subtype(*base, family)
                        && unsafe { base.as_ref() }.slots().new.is_some()
                })
            })
    } else {
        None
    };
    let ty = match host_base.or(builtin_layout_base) {
        // **`AB-58`／`AB-37`**：宿主类型的 Python 子类**继承同一布局**——载荷按**同一尺寸**
        // 由 VM 分配（宿主无需参与），槽位沿用基类的 `dealloc`／`traverse`／终结器；
        // **没有**默认 `new`：宿主类型实例由宿主经 `pa_newhandle` 建（AB-58）
        Some(base) => {
            // SAFETY: base 由注册表持有。
            let base_info = unsafe { base.as_ref() };
            // **内置布局基类的子类也要 `__del__`**（round 111 真 bug 修 ✗）：参照里
            // `class A(list): def __del__(self): ...` 的实例在释放时**会**调终结器 ✓；
            // 先前子类槽只继承布局／`new`／属性面／repr／str ✗、没继承终结器 ✗
            // ⇒ `list_tests.test_free_after_iterating`（`support.check_free_after_iterating`）里
            // `done` 永远 False ✗。`python_level_finalize` 自己在 MRO 里找不到 `__del__` 时直接返回 ✓
            // ⇒ 对所有内置布局子类一律装上不改变无 `__del__` 类的行为 ✓。
            let slots = base_info
                .slots()
                .inherit_host_layout_with_new()
                .with_finalize(crate::python_level_finalize);
            let created = instance.new_type(static_name, base_info.instance_size(), slots);
            // 宿主钩子（`dealloc`／`traverse`）随布局一起继承
            if let (Some(dealloc), Some(traverse)) =
                (base_info.host_dealloc(), base_info.host_traverse())
            {
                // SAFETY: created 由注册表持有。
                unsafe { created.as_ref() }.set_host_hooks(dealloc, traverse);
            }
            // 布局固定 ⇒ 实例字典**另行挂载**（`OM-14`）
            // SAFETY: 同上。
            unsafe { created.as_ref() }.mark_external_instance_dict();
            created
        }
        None => {
            let created = instance.new_type(
                static_name,
                core::mem::size_of::<crate::AttributeObject>(),
                crate::AttributeObject::slots().with_new(crate::builtin_objects::attribute_new),
            );
            // SAFETY: created 由注册表持有。
            unsafe { created.as_ref() }.mark_has_instance_dict();
            created
        }
    };

    // **`__bases__` 要保留"显式给出的冗余基类"**（round 76 真 bug 修 ✗）：先前把"被更派生基类
    // 覆盖的基类"（典型：`class C(B, object)` 里的 `object`）**从类型基类里剔掉** ✗ ——
    // 布局／元类型那一半确实该用剔除后的表 ✓，但**类型自己的 `__bases__`／MRO 序列**照参照要保留
    // 显式基类 ✓（参照：`class C(B, object)` ⇒ `C.__bases__ == (B, object)` ✓；
    // `test_metaclass` 的 doctest 钉住 ✓）。C3 合并本来就会去重 ⇒ MRO 不受影响 ✓。
    // **元类覆写了 `mro`**（round 85，参照口径）：`type.__new__` 用 `metaclass.mro(cls)` 的结果当 MRO ✓
    //（`test_metaclass` 的 `class Meta(type): def mro(cls): return (cls, Base, object)` ⇒
    // `WeirdClass.value` 走 Base ✓）。默认 `type.mro` 是本层特殊名实现（不在字典里）⇒ 这里只认
    // **元类自己字典里**的覆写 ✓；没有就走 C3（`register_bases`）✓。
    let chosen_metaclass = requested_metaclass.unwrap_or(effective_metaclass);
    let custom_mro = if chosen_metaclass != instance.metatype() {
        instance
            .type_lookup_owner(chosen_metaclass, "mro")
            .filter(|(owner, _)| *owner == chosen_metaclass)
            .map(|(_, found)| found)
    } else {
        None
    };
    let mut registered = false;
    if let Some(found) = custom_mro {
        let ty_header = ty.cast::<Header>();
        // SAFETY: found 由元类字典持有；ty 是本函数刚造出的类对象；`bound_self` 是借用 ✓。
        unsafe { instance.incref_object(found.as_ptr()) };
        let outcome = crate::executor::call::call_callable(
            instance,
            found,
            Some(ty_header),
            Vec::new(),
            Vec::new(),
            0,
        );
        instance.release(found);
        let result = outcome?;
        let items = instance
            .tuple_items(result)
            .ok_or_else(|| raise_builtin(instance, "TypeError", "mro() 要回一个 tuple"))?;
        let mut custom_order: Vec<NonNull<TypeObject>> = Vec::with_capacity(items.len());
        for item in &items {
            let Some(entry) = instance.as_type(*item) else {
                instance.release(result);
                return Err(raise_builtin(
                    instance,
                    "TypeError",
                    "mro() 的条目必须是类型",
                ));
            };
            custom_order.push(entry);
        }
        instance.release(result);
        if custom_order.first().copied() != Some(ty.cast::<TypeObject>()) {
            return Err(raise_builtin(
                instance,
                "TypeError",
                "mro() 的第一项必须是类自己",
            ));
        }
        // SAFETY: ty 由注册表持有（`new_type` 已登记）。
        unsafe { ty.as_ref() }.set_bases(base_types.clone(), custom_order);
        registered = true;
    }
    if !registered && instance.register_bases(ty, base_types).is_none() {
        return Err(raise_builtin(
            instance,
            "TypeError",
            "Cannot create a consistent method resolution order (MRO) for bases",
        ));
    }

    // **元类型要**在跑 `__set_name__` **之前**落到类对象上** ✓（第 410 轮，task-21 G5 ✓）：
    // 参照的 `type.__new__` 分配类时就以**派生元类**为 `ob_type` ✓ ⇒ `__set_name__` 里
    // `type(owner)`／元类方法／元类描述符都可见 ✓（真 `enum.py:313` 的
    // `enum_class._add_member_(…)` 是**元类方法** ✓）。先前这行在 `__set_name__` 循环**之后** ✗
    // ⇒ 那里 `type(owner)` 是 `type` ✗ ⇒ `AttributeError: 'type' object has no attribute
    // '_add_member_'` ✗（最小复现 `enum_probes/setname_meta.py` ✓）。
    // 显式 `metaclass=` 优先 ✓；否则取**基类里最派生的那个元类型** ✓（参照的 OM-13 口径 ✓）。
    let chosen = requested_metaclass.unwrap_or(effective_metaclass);
    if chosen != instance.metatype() {
        // SAFETY: ty 是本函数刚造出的类对象（头部在首位 ✓）；chosen 是注册表里的类型 ✓。
        unsafe { ty.cast::<Header>().as_ref() }.set_ty(chosen);
    }

    // **Python 子类要有实例字典**（第 609 轮真缺口修 ✓）：参照里 `class N(int)`／`class S(str)` 的实例
    // **能挂属性** ✓（`self.name = …` ✓ —— `re/_constants.py:70` 的 `_NamedIntConstant` 正是这个写法 ✓，
    // 而我们先前报 `'int' object has no attribute 'name' and no __dict__ …` ✗）。
    // 机制现成 ✓：`HAS_INSTANCE_DICT` 这一位决定有没有字典 ✓，非内联布局的实例走**头部那一格** ✓
    //（`mounted_instance_dict` → `header.store_instance_dict` ✓）⇒ 这里只需把位置上 ✓，**不新造通道** ✗。
    if !unsafe { ty.as_ref() }.has_inline_instance_dict() {
        // **用 `OM-14` 那个"字典另行挂头部"的标法** ✓ —— 不能用 `mark_has_instance_dict()` ✗：
        // 它会**连 `GENERIC_ALLOCATION` 一起置上** ✗（`type_object.rs:351` ✓）⇒ 实例化那边按
        // "通用分配 ⇒ 带实参就报 `X() takes no arguments`" ✗ ⇒ `N(3)` 当场报错 ✓（本轮实测 ✓）。
        // SAFETY: ty 是刚建好的类，由注册表持有。
        unsafe { ty.as_ref() }.mark_external_instance_dict();
    }

    // **`__slots__` 处理**（task-13 #b；round 147/150 的既有面保留）：
    // ① 取**源码名字表**并按参照校验（str＝一个名字；其余按可迭代取；名字必须是标识符；
    //    元素必须是 str —— 报错文案照 3.14.4 实测）；
    // ② 按 `BC-66` 规则改写**私有槽名**（`__x` ⇒ `_C__x`；类名剥前导下划线；全下划线类名不改）；
    // ③ 与类变量冲突照参照报 `ValueError`（类命名空间的键已被编译器按同一规则改写）；
    // ④ 槽名表放进 `Instance::type_slots` ⇒ `instance_attribute_set` 对非槽名报参照的
    //    `AttributeError` ✓（`test_descrtut` 的 tut2 ✓）；值本身仍存在实例字典里
    //    （槽即字典键 ✓，完整"无实例字典"语义随后收 ✓）；
    // ⑤ 每个槽在**类型字典**里放一个 `member_descriptor`（见下方搬完命名空间后的那段）。
    let mut slot_names: Option<Vec<String>> = None;
    if let Some(slots_value) = instance.dict_get(namespace, "__slots__") {
        let source_names = slot_source_names(instance, slots_value)?;
        // **私有名改写**（round 150 真 bug 修 ✗，task-13 #b 补齐）：槽名与实例属性写入都走
        // 编译器改写后的键 ✓ ⇒ 槽表/描述符名必须用同一套改写后的名字，否则
        // `__slots__ = ('__num',)` 的类写 `self.__num` 会撞"非槽名"✗（`test_binop.Rat` ✓）。
        let class_name = unsafe { ty.as_ref() }.name();
        let mangled: Vec<String> = source_names
            .iter()
            .map(|slot| mangle_slot_name(class_name, slot))
            .collect();
        // **与类变量冲突**：参照原话 `ValueError: '<名>' in __slots__ conflicts with class variable`
        // （实测：冲突判据用的是**改写后的槽名**，如 `_Dyn__x`）。
        if let Some(entries) = instance.dict_entries(namespace) {
            for slot in &mangled {
                let conflicts = entries
                    .iter()
                    .any(|(key, _)| instance.text_of(*key) == Some(slot.as_str()));
                if conflicts {
                    return Err(raise_builtin(
                        instance,
                        "ValueError",
                        &format!("'{slot}' in __slots__ conflicts with class variable"),
                    ));
                }
            }
        }
        // **空 `__slots__` 也要登记**（round 218 真 bug 修 ✗）：`__slots__ = ()` 表示
        // "**没有**实例字典"⇒ 非槽名属性写入必须报 `AttributeError` ✓；先前空表不登记
        // ⇒ 放行 ✗（`namedtuple` 的 `p.x = 5` ✓）。
        instance.register_type_slots(ty, mangled.clone());
        slot_names = Some(mangled);
    }

    // 把类体的命名空间搬进**类型字典**（`OM-11` 的属性通道就是查它）
    // SAFETY: namespace 是刚造的 dict。
    let mapping = unsafe { &*namespace.as_ptr().cast::<DictObject>() };
    let entries = mapping.entries();
    // 把类命名空间搬进**类型字典**（`OM-11` 的属性通道就是查它）。
    //
    // 键**原样放进**（不另造一份）：`insert_raw` 是转移语义 ⇒ 各新增一份引用；
    // 两个字典共享同一个键对象是正常的（参照实现里键都是 intern 的字符串）。
    //
    // 历史记录：这里曾经观察到**随机堆损坏**，一度被误判为"键共享"引起（当时用"各自持键"绕开）。
    // 真因是 `class_body_frame` 里少了一次 `incref`：`Owned::new` 收的是**新引用**，
    // 我却把类体函数自己那份 code 引用交了出去，守卫析构时多释放一次。修好之后
    // 共享键版本连跑 20 次全绿。
    let type_dict = match unsafe { ty.as_ref() }.dict() {
        Some(mapping) => mapping,
        None => {
            let mapping = instance
                .alloc(DictObject::new(
                    instance.hot_type(HotId::Dict).expect("dict 已登记"),
                    core::cell::RefCell::new(Vec::new()),
                ))
                .into_raw()
                .cast::<Header>();
            // SAFETY: ty 由注册表持有。
            unsafe { ty.as_ref() }.set_dict(Some(mapping));
            mapping
        }
    };
    // **两遍走**（第 410 轮，task-21 G5 后续 ✓；参照 `type_new_set_attrs` ＋ `type_new_set_names`
    // 就是两遍 ✓）：
    // ① 先把**全部**命名空间项搬进类型字典；
    // ② 再按**插入序**逐个跑 `__set_name__` ✓。
    // 先前两件事**同一个循环**里交错 ✗ ⇒ 先出现的描述符的 `__set_name__` 看不到**后面才插入**的
    // 类属性 ✗（真 `enum.py` 的 `_proto_member.__set_name__` 要读/写 `enum_class._member_names_`
    // —— 那个键在 `_proto_member` 项之后才进字典 ✗ ⇒ 成员造出来了，`_member_names_` 却还是空 ✓，
    // 于是 `STRICT, CONFORM, EJECT, KEEP = FlagBoundary` 报
    // `ValueError: not enough values to unpack (expected 4, got 0)` ✗）。
    // 每一遍都按**命名空间插入序** ✓（参照的 `__set_name__` 次序也是定义序 ✓）。
    let mut items: Vec<(NonNull<Header>, NonNull<Header>)> = Vec::with_capacity(entries.len());
    // **诊断（round 96，`PYAWA_CLASS_KEY_TRACE=1`）**：搬运命名空间时键/值是否还活着 ✓。
    if crate::diag::flag_site!("PYAWA_CLASS_KEY_TRACE") {
        for (key, value) in &entries {
            let key_live = instance.is_live_address(*key);
            let value_live = instance.is_live_address(*value);
            let key_freed = instance.was_freed(*key);
            let value_freed = instance.was_freed(*value);
            if key_freed || value_freed {
                eprintln!(
                    "[class-key] name={name} namespace={namespace:p} entries={} key={:p}(live={key_live},freed={key_freed}) value={:p}(live={value_live},freed={value_freed})",
                    entries.len(),
                    key.as_ptr(),
                    value.as_ptr()
                );
            }
        }
    }
    // **类自己的限定名**（task-13 #c，**一处真相**：`Instance::type_qualname_value`）：
    // 编译器把定义处的完整 qualname 写进了类命名空间（`N2.D`／`outer.<locals>.K`）。
    let class_qualname = instance.type_qualname_value(ty.cast::<Header>());
    for (key, value) in entries {
        // **`BC-4`＋task-13 #c**：类体里的**函数**要把 `co_qualname` 补成**完整**限定名
        // （`N2.D.m`／`outer.<locals>.K.km`）。参照实现由**编译器**写死；本层编译器只发射
        // `<简单类名>.<源名>`（`D.m`）⇒ 这里按类的完整 qualname 补前缀（见
        // `Instance::code_with_qualname` 的说明）。
        let replacement = requalified_method(instance, &name, &class_qualname, key, value);
        // **`__qualname__` 的存放位置**（task-13 #d）：参照 3.14 的 `type_new` 把它收进类型槽、
        // 类字典里**不出现**这个公开键 ⇒ 本层存进私有键（`TYPE_QUALNAME_KEY`）——
        // 这样 `C.__dict__` 与参照一致，`inspect.getattr_static(C, "__qualname__")` 才会落到
        // `type.__dict__` 的 getset 描述符上（值由 `Instance::type_qualname_value` 读）。
        let storage_key = if instance.text_value(key).as_deref() == Some("__qualname__") {
            instance.new_str(TYPE_QUALNAME_KEY)
        } else {
            // SAFETY: 键由命名空间持有，各新增一份（insert_raw 是转移语义）。
            unsafe { instance.incref_object(key.as_ptr()) };
            key
        };
        // SAFETY: 值由命名空间持有，各新增一份（insert_raw 是转移语义）；
        // 替换出来的新函数**自带一份**，故那时不再 incref。
        match &replacement {
            Some(_) => {}
            // SAFETY: 同上。
            None => unsafe { instance.incref_object(value.as_ptr()) },
        }
        let value = replacement.unwrap_or(value);
        // **`type.__new__` 自动把类体里的 `__new__` 包成 `staticmethod`** ✓（第 411 轮，task-22 ✓）：
        // 参照实测：`class C: def __new__(cls): …` ⇒ `C.__dict__['__new__']` 是 **staticmethod** ✓
        // ⇒ `C.__dict__['__new__'].__func__` 可取 ✓。真 `enum.py` 的 `_simple_enum` 正是
        // `__new__ = cls.__dict__.get('__new__'); new_member = __new__.__func__` ✓（http 一族）。
        // 先前不包 ⇒ `'function' object has no attribute '__func__'` ✗。
        let value = if instance.text_value(key).is_some_and(|text| text == "__new__")
            && instance.type_name(instance.type_of(value)) == "function"
        {
            let static_type = instance.hot_type(HotId::StaticMethod)
                .expect("staticmethod 在引导期已登记");
            instance.retain(value);
            instance
                .alloc(crate::builtin_objects::StaticMethodObject::new(
                    static_type, value,
                ))
                .into_raw()
                .cast::<crate::Header>()
        } else {
            value
        };
        // SAFETY: type_dict 由类型对象持有，存活。
        unsafe { &*type_dict.as_ptr().cast::<DictObject>() }.insert_raw(storage_key, value);
        items.push((storage_key, value));
    }
    // **`__slots__` 的 `member_descriptor` 进类型字典**（task-13 #b）：参照 3.14.4 里每个槽名在类
    // 字典里有一个 `member_descriptor`（`C.__dict__['_C__x']`；`__name__`／`__qualname__`＝
    // `<类 qualname>.<槽名>`／`__objclass__` ✓）。槽值仍存在**实例字典**的槽键里
    // （完整"无实例字典"语义未接，如实登记）；`__get__` 分派见 `getset_descriptor_get` 的 "member"。
    if let Some(slot_names) = slot_names {
        let member_type = instance
            .hot_type(HotId::MemberDescriptor)
            .expect("member_descriptor 在引导期已登记");
        let class_qualname = instance.type_qualname_value(ty.cast::<Header>());
        for slot in slot_names {
            // **重复槽名只建一个描述符**（参照 `__slots__ = ('q','q')` 的类字典只有一个 `q`）。
            if instance.dict_get(type_dict, &slot).is_some() {
                continue;
            }
            let qualname = instance.new_str(&format!("{class_qualname}.{slot}"));
            let descriptor = instance.descriptor_instance(
                member_type,
                "member",
                &slot,
                Some(ty),
                &[("__qualname__", qualname)],
            );
            // SAFETY: `qualname` 是上面刚造的新引用、字典已另存一份。
            unsafe { instance.release_object(qualname.as_ptr()) };
            let key = instance.new_str(&slot);
            // SAFETY: type_dict 由类型对象持有、存活；`insert_raw` 是**转移**语义
            // （键与描述符各交出一份引用）。
            unsafe { &*type_dict.as_ptr().cast::<DictObject>() }.insert_raw(key, descriptor);
        }
    }

    // **第二遍：`__set_name__`**（实测 3.14）：对**本类自己命名空间**的每一项（按**插入序**），
    // 若它有 `__set_name__` 就调一次 `(类对象, 属性名)`——继承项不在此循环里，故不会重调；
    // 没有该方法的项跳过；**抛错原样传播**（本函数本来就返回 `Result`）。
    for (key, value) in items {
        if instance.text_value(key).is_some() {
            match crate::executor::attribute::attribute_optional(instance, value, "__set_name__") {
                Ok(Some(setter)) => {
                    let class_value = ty.cast::<Header>();
                    // SAFETY: setter 是刚取到的新引用；key 由命名空间持有。
                    let outcome = crate::executor::call::call_value(
                        instance,
                        setter,
                        &[class_value, key],
                        &[],
                    );
                    instance.release(setter);
                    match outcome {
                        Ok(result) => instance.release(result),
                        Err(error) => {
                            // **PEP 678 自动 note**（round 65，参照 `type_new_set_attrs` 口径）：
                            // `Error calling __set_name__ on 'Descriptor' instance 'attr' in 'C'` ✓
                            //（`test_subclassinit.test_set_name_error` 读 `__notes__` ✓）。
                            if let crate::executor::ExecError::Raised { exception } = &error {
                                let describing = instance.type_name(instance.type_of(value)).to_owned();
                                let attribute = instance.text_value(key).unwrap_or_default();
                                let note = format!(
                                    "Error calling __set_name__ on '{describing}' instance '{attribute}' in '{name}'"
                                );
                                crate::builtin_objects::add_exception_note(
                                    instance, exception.get(), &note,
                                );
                            }
                            return Err(error);
                        }
                    }
                }
                Ok(None) => {}
                Err(error) => return Err(error),
            }
        }
    }
    // **不在这里释放 namespace** ✗（第 504 轮真 bug 修）：本函数的两个调用方**所有权不同** ——
    // ① `build_class_native`（`classes.rs:318`）传的是**自有**引用 ✓；② `type.__new__`
    // （`builtin_objects.rs:1139`）传的是**调用实参** ✓，那份由调用机制负责释放 ✗。
    // 在函数里释放 ⇒ ② 那条路**双重释放** ⇒ "对已释放对象 decref：类型 dict"（`loop_class.py` 必崩 ✓）。
    // 约定改为：**本函数只借用** ✓，各自释放自己那份 ✓。

    // `__init_subclass__`（`OM-14` 的类创建钩子）：照参照**经新类的 MRO 找一次**并调用 ✓ ——
    // **类关键字**（去掉 `metaclass` ✓）原样转交 ✓（task-24 尾件 ✓）。
    let mut subclass_keywords: Vec<(NonNull<Header>, NonNull<Header>)> = Vec::new();
    for (key, value) in class_keywords {
        // SAFETY: 键由调用方保证存活。
        // P3-38 S2c：内部关键字名比较走合法视图（WTF-8 ⇒ false，不 panic ✓）
        let is_metaclass = unsafe { key.as_ref() }.ty() == instance.singletons().str_type()
            && instance.text_of(*key) == Some("metaclass");
        if !is_metaclass {
            subclass_keywords.push((*key, *value));
        }
    }
    crate::executor::call::call_init_subclass(
        instance,
        ty.cast::<Header>(),
        &subclass_keywords,
    )?;

    // **登记为"动态（用户）类类型"**（round 99）：参与孤儿类型回收 ✓（见 `Instance::user_types`）。
    instance.register_user_type(ty.cast::<Header>());
    // SAFETY: ty 由注册表持有；这里新增一份引用交给调用方。
    unsafe { instance.incref_object(ty.cast::<Header>().as_ptr()) };
    Ok(ty.cast::<Header>())
}
