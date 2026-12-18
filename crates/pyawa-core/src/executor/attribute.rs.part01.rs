use crate::HotId;
use crate::executor::{instance_attribute_set, instance_attributes, mounted_instance_dict, raise_builtin, super_lookup};
use crate::executor::Attribute;
use crate::executor::ExecError;
use crate::header::Header;
use crate::instance::Instance;
use crate::builtin_objects::MethodObject;
use core::ptr::NonNull;


/// `type.__subclasses__()` ✓（第 722 轮）：**直接**子类列表 ✓（按"基类里有它"反查注册表 ✓）——
/// `Lib/_py_abc.py:132` 的 ABC 递归子类检查要它 ✓。
/// `type.__prepare__(*args, **kwds)`：默认元类给空 `dict` ✓（参数忽略 ✓）。
pub(crate) fn type_prepare_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    Ok(instance.new_dict())
}

fn type_subclasses_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(object) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "__subclasses__() 缺少 self"));
    };
    // SAFETY: 绑定契约保证 `object` 是类型对象。
    let class = object.cast::<crate::TypeObject>();
    // `new_list` **吃掉**每项的引用 ✓ ⇒ 这里各 `retain` 一份交出去 ✓。
    let items: Vec<NonNull<Header>> = instance
        .registered_types()
        .into_iter()
        .filter(|candidate| {
            // SAFETY: 注册表里的类型都存活。
            unsafe { candidate.as_ref() }.bases().contains(&class)
        })
        .map(|candidate| instance.retain(candidate.cast::<Header>()))
        .collect();
    Ok(instance.new_list(items))
}

/// `type.mro()` ✓（第 722 轮）：交回**列表** ✓（参照口径 ✓；`__mro__` 那个属性给的是**元组** ✓）。
fn type_mro_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let Some(object) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "mro() 缺少 self"));
    };
    // **列表要自己那份引用**（round 105 真 bug 修 ✗）：`TypeObject::mro()` 给的是**注册表借用的**
    // 裸指针，而 `new_list` 的契约是**接手新引用** ⇒ 先前直接把借用塞进去 ✗ ⇒ 列表释放时
    // `list_clear` 对每个类型多减一次（`test_descr` 的 `对已释放对象 decref：类型 type` ✓；
    // 同轮的 `__mro__`／`__bases__`／`__subclasses__` 都 retain 了，唯独 `mro()` 漏 ✓）。
    // SAFETY: 绑定契约保证 `object` 是类型对象。
    let items: Vec<NonNull<Header>> = unsafe { object.cast::<crate::TypeObject>().as_ref() }
        .mro()
        .into_iter()
        .map(|base| instance.retain(base.cast::<Header>()))
        .collect();
    Ok(instance.new_list(items))
}


/// `LOAD_ATTR` 一族的查找顺序（本层口径，写在注释里以免以后漂）：
///
/// ① 实例字典（**非数据描述符**会被它遮住：函数就是非数据描述符，故实例属性优先）
/// ② 类型字典（沿 MRO）：查到**函数**就是取方法，查到别的值就原样返回
/// ③ 都没有 ⇒ [`ExecError::AttributeNotFound`]
/// **`LOAD_ATTR` 的协议口径** ✓（第 712 轮）：先走属性通道 ✓，找不到再问类型的 `__getattr__` ✓
///（参照的规矩 ✓ —— 与内建 `getattr(obj, 名)` **一处真相** ✓）。回退拿到的值包成 `Attribute::Owned` ✓。
/// **放弃一次属性查找的 `Err`**（round 170/171 真泄漏修 ✗；公开给"回退前还异常"的调用方 ✓）：`raise()` 给异常对象加过一份
/// `Err(Raised)` 的引用以及 `pending_exception` 槽的一份保活；`__getattr__` 回退路径在
/// "原始查找失败、但回退成功"时**必须把原始异常两份都还掉**，否则每走一次 `__getattr__`
/// 就漏一颗 `AttributeError`（其回溯／帧链随之被钉住 ⇒ `test_weakref` 的 1.48 M live ✗）。
pub(crate) fn discard_attribute_error(instance: &Instance, error: &ExecError) {
    discard_lookup_error(instance, error);
}

fn discard_lookup_error(_instance: &Instance, error: &ExecError) {
    if let ExecError::Raised { exception } = error {
        exception.discard();
    }
}

pub(crate) fn attribute_lookup_with_getattr(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Result<Attribute, ExecError> {
    match attribute_lookup(instance, object, name) {
        Ok(found) => Ok(found),
        Err(error) => {
            // 守卫 ①：找 `__getattr__` 自身时不再回退 ✓（免得自递归 ✓）。
            if name == "__getattr__" {
                return Err(error);
            }
            // **PEP 562**：**模块自己的** `__getattr__`（在模块命名空间里 ✓，不在类型 MRO 上 ✗）——
            // `typing.Match`／`Match = __getattr__('Match')` 那条懒建路 ✓（`Lib/typing.py:3827` ✓）。
            if let Some(value) = crate::executor::module_getattr_missing(instance, object, name) {
                // **原始查找失败的那颗异常要还**（round 170 真泄漏修 ✗）。
                discard_lookup_error(instance, &error);
                return Ok(Attribute::Owned(value));
            }
            // 守卫 ②：**类型 MRO 上真的没有 `__getattr__`** 就直接把**原始错误**抛回去 ✓ ——
            // 不能直接去 `attribute_lookup` ✗：那对**内建类型**会冒出它**自己**的
            // `'coroutine' object has no attribute '__getattr__'` ✗，把本该报的 `__next__` 顶掉 ✓
            //（实测 `crates/pyawa-core/tests/coroutines.rs:243` 就是这么红的 ✓）。
            if instance
                .type_lookup(unsafe { object.as_ref() }.ty(), "__getattr__")
                .is_none()
            {
                return Err(error);
            }
            match attribute_lookup(instance, object, "__getattr__") {
                Ok(Attribute::Method { function, this }) => {
                    // **原始查找失败的那颗异常要还**（round 170 真泄漏修 ✗）。
                    discard_lookup_error(instance, &error);
                    let name_object = instance.new_str(name);
                    let found = crate::executor::call::call_callable(
                        instance,
                        function,
                        Some(this),
                        vec![name_object],
                        Vec::new(),
                        0,
                    );
                    match found {
                        Ok(found) => Ok(Attribute::Owned(found)),
                        Err(failure) => Err(failure),
                    }
                }
                _ => Err(error),
            }
        }
    }
}

pub(crate) fn attribute_lookup(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Result<Attribute, ExecError> {
    // **性能（2026-11-14）**：`__text_signature__`／`__module__` 两条旁表投影**不在**这里做——
    // 它们已下沉到**各自类型的 `getattr` 槽**（`builtin_function_getattr`／`host_function_getattr`，
    // 见下文 ① 类型自己的槽）⇒ 通用属性读路径不再为每个名字付两次字符串比较。
    // **用户 `__getattribute__` 优先**（round 87，参照 `PyObject_GenericGetAttr` 之前的
    // `tp_getattro` 语义）：类型 MRO 上**覆写**了 `__getattribute__` ⇒ `getattr(obj, 名)`／
    // `obj.名` 一律先调它 ✓。守卫：钩子执行期间（`object.__getattribute__` → `attribute_read`）
    // 不再重入 ✓；`__getattribute__` 这个名字本身也不派发 ✓（否则取钩子就递归 ✓）。
    if name != "__getattribute__" && object != instance.singletons().none() {
        // 类型对象走自己的 `type` 通道（元类 `__getattribute__` 另案 ✓）。
        if !instance.is_type_object(object) && !instance.getattribute_dispatching() {
            let object_type = unsafe { object.as_ref() }.ty();
            if let Some((owner, hook)) = instance.type_lookup_owner(object_type, "__getattribute__") {
                let object_default = instance.hot_type(HotId::Object);
                if !object_default.is_some_and(|default| default == owner) {
                    let name_object = instance.new_str(name);
                    instance.set_getattribute_dispatching(true);
                    let result = crate::executor::call::call_callable(
                        instance,
                        hook,
                        Some(object),
                        vec![name_object],
                        Vec::new(),
                        0,
                    );
                    instance.set_getattribute_dispatching(false);
                    return result.map(Attribute::Owned);
                }
            }
        }
    }
    // ① 类型自己的 `getattr` 槽（`OM-11`）——**内建类型的属性通道**，不许旁路
    // SAFETY: object 是存活对象。
    let object_type = unsafe { object.as_ref() }.ty();

    // ①.0 **`f.__annotations__`** 要**调用** `__annotate__`（有异常通道）⇒ 放在槽之前单独处理
    match attribute_lookup_specials(instance, object, name)? {
        Some(found) => return Ok(found),
        None => {}
    }
    if let Some(mapping) = instance_attributes(instance, object) {
        // **只有真的是 `dict` 才能按 `DictObject` 取项** ✓（第 185 轮实证 ✓）：`instance_attributes` 也可能给出
        // **内联属性对象**（布局不同 ✗）⇒ 照 `DictObject` 强转会**未对齐指针** ⇒ 直接 abort ✗
        //（实测就是 `executor.rs` 那行的 misaligned panic ✗）。不是 dict 就跳过这一支 ✓。
        // **按类型指针比较**（round 175 热路径）：`type_name()` 会**每次都分配一个 `String`** ✗
        // （所有属性读的公共税）；`type_named("dict")` 是 O(1) 名字索引、零分配 ✓。
        let is_dict = instance.hot_type(HotId::Dict)
            .is_some_and(|dict| instance.type_of(mapping) == dict);
        // **哈希索引**（round 73 性能真 bug 修 ✗）：先前把实例字典 `entries()` **整份克隆**后线性找
        // ✗ ⇒ 每次属性读一次分配＋扫描（实测空类实例属性读 4.4 µs ✗，全部脚本的公共税）。
        // 实例字典的键恒为 `str`（属性名）⇒ 直接用 `dict_get`（字符串键哈希索引，**不克隆**）✓。
        let found = if is_dict {
            instance.dict_get(mapping, name)
        } else {
            None
        };
        if let Some(value) = found {
            // **类对象不走这条** ✗（第 235 轮真 bug 修复 ✓）：类自己的名字空间归 **③** 管 ✓ ——
            // 那里会走**描述符协议** ✓。先前这里**直接给原值** ✗ ⇒ 只要**类级**取一个描述符就拿到
            // **描述符对象本身** ✗（`class R: __get__…` ＋ `class E: r = R()` ⇒ `E.r` 给 `<R object …>` ✗，
            // 参照给 `__get__(None, E)` 的结果 ✓；而 `E().r` 走另一条路 ✓、一直是好的 ✓）。
            if !instance.is_type_object(object) {
                // **数据描述符优先于实例字典** ✓（`P3-17` 正路的前提；参照 `type.__getattribute__`
                // 的顺序是「数据描述符 → 实例字典 → 非数据描述符」✓）：
                // `function.__name__` 一类**可写 getset** 与 `property` 都是数据描述符 ✓ ——
                // 它们存在类型 MRO 上时，实例字典里同名的项**不得**把它们遮住 ✓。
                // 非数据描述符（普通函数 ✓）仍由实例字典优先 ✓ —— 与上方 ① 的口径一致 ✓。
                if let Some(descriptor) = instance.type_lookup(object_type, name) {
                    // SAFETY: descriptor 由类型字典持有，存活。
                    let descriptor_type = unsafe { descriptor.as_ref() }.ty();
                    let data_descriptor =
                        instance.type_lookup(descriptor_type, "__set__").is_some()
                            || instance.type_lookup(descriptor_type, "__delete__").is_some();
                    if data_descriptor {
                        if let Some(get) = instance.type_lookup(descriptor_type, "__get__") {
                            let this = instance.retain(object);
                            let owner = object_type.cast::<Header>();
                            instance.retain(owner);
                            let result = crate::executor::call_callable(
                                instance,
                                get,
                                Some(descriptor),
                                vec![this, owner],
                                Vec::new(),
                                0,
                            )?;
                            return Ok(Attribute::Value(result));
                        }
                    }
                }
                return Ok(Attribute::Value(value));
            }
        }
    }

    // ③ 类型字典沿 MRO
    // **对象自己就是类型对象时，要查"它自己"的字典与 MRO** ✓（第 159 轮真 bug ✓）：
    //   `class C: x = 2` 之后 `C.x` 先前报 `AttributeError: 'type' object has no attribute 'x'` ✗
    //   —— 因为这里查的是对象**类型**的字典（对 `C` 来说是 `type` ✗），而不是 `C` 自己的名字空间 ✗。
    //   `Lib/` 里「类名.属性」遍地都是 ✓ ⇒ 这条必须对 ✓。
    let lookup_type = if instance.is_type_object(object) {
        // SAFETY: 刚判过它是类型对象 ⇒ 头部就在同一地址上。
        Some(object.cast::<crate::TypeObject>())
    } else {
        Some(object_type)
    };
    if let Some(found) = lookup_type.and_then(|ty| instance.type_lookup(ty, name)) {
        // **内建类型级 dunder 的"每类型一份"包装器**（round 103；动机见 `Instance::type_dunders`）：
        // 只对**注册表里的内建类型**（`type_named(名字)` 能取回同一对象 ✓）且该名字**来自 `object`
        // 的默认实现**时生效 ✓ —— 参照里 `list.__repr__`／`dict.__repr__` 各是各的 slot wrapper ✓；
        // 用户类保持原样 ✓（`C.__repr__ is object.__repr__` 与参照一致 ✓）。
        if instance.is_type_object(object) && name == "__repr__" {
            if let Some(lookup) = lookup_type {
                let registered = instance.type_named(&instance.type_name(lookup)) == Some(lookup);
                let from_object = instance
                    .type_lookup_owner(lookup, name)
                    .is_some_and(|(owner, _)| Some(owner) == instance.hot_type(HotId::Object));
                // **不再要求 `registered`**（round 113）：用户子类（`class dict2(dict)`）也要与
                // "声明 repr 槽的基类"共用同一个 `__repr__` 对象 ✓（`registered` 对用户类名
                // 的登记口径不稳 ⇒ 先前直接退回 object 的包装器 ⇒ `dict2.__repr__ is dict.__repr__`
                // 为假 ✗ ⇒ `pprint._dispatch` 查不到 `_pprint_dict` ⇒ 子类 dict 不换行 ✗）。
                let _ = registered;
                if from_object {
                    // **子类的 `type.__repr__` 要与"声明 repr 槽的那个基类"是同一个对象** ✓
                    // （round 113）：参照 `class D(dict): pass` ⇒ `D.__repr__ is dict.__repr__` ✓
                    // ⇒ `pprint._dispatch` 按 `type(obj).__repr__` 查表才命中 `_pprint_dict` ✓。
                    // 先前对**每个**子类各造一份包装器 ✗ ⇒ dict 子类的 pformat 不被换行 ✗
                    //（`test_pprint.test_basic_line_wrap` 的 `dict2` 档 ✓）。这里沿 MRO 找
                    // **第一个带自定义 repr 槽**的类型当包装器归属 ✓；都没有就用自己 ✓。
                    // **"声明 repr 槽"的那个基类**：子类继承的槽指针与基类**相同** ⇒ 跳过
                    //（比较函数指针 ✓：`dict2` 的 repr 槽就是从 `dict` 拷来的 ✓）。
                    let mro = unsafe { lookup.as_ref() }.mro();
                    let mut owner = lookup;
                    for (position, candidate) in mro.iter().enumerate() {
                        // SAFETY: candidate 由注册表持有。
                        let repr_slot = unsafe { candidate.as_ref() }.slots().repr;
                        if repr_slot.is_none() {
                            continue;
                        }
                        // 函数指针比较按地址（同一 crate 内继承拷贝的地址相同 ✓；用 `usize`
                        // 规避 "function pointer comparisons" 的 lint ✓）。
                        let repr_address = repr_slot.map(|function| function as usize);
                        let inherited = mro.get(position + 1).is_some_and(|next| {
                            // SAFETY: next 由注册表持有。
                            unsafe { next.as_ref() }.slots().repr.map(|function| function as usize)
                                == repr_address
                        });
                        if !inherited {
                            owner = *candidate;
                            break;
                        }
                    }
                    let wrapper = instance.type_dunder_wrapper(
                        owner,
                        "__repr__",
                        crate::builtin::object::object_repr_slot_native as crate::NativeFn,
                    );
                    return Ok(Attribute::Owned(wrapper));
                }
            }
        }
        // SAFETY: found 由类型字典持有。
        let found_ty = unsafe { found.as_ref() }.ty();
        if found_ty == instance.hot_type(HotId::Function).expect("function 已登记") {
            // **类访问 ⇒ 不绑定** ✗（第 192 轮真 bug 修复 ✓）：参照实测 `D.deco`（沿**类自己的 MRO**
            // 取到的普通函数 ✓）给的是 `<function D.deco at …>` ✓ —— **不绑定** ✓；本层先前一律绑成
            // `<bound method D.deco of <class 'D'>>` ✗ ⇒ 于是 `@D.deco` 那条**类装饰器**把宿主 `D`
            // 当成新类传了 ✗（`Lib/genericpath.py:194` 的 `@object.__new__` 也栽在这一步 ✓）。
            //
            // **注意** ✓：**元类那一层**（`Base.hello()` ✓）**仍要绑** ✓ —— 那里"类"是**元类型的实例** ✓，
            // 与这里"沿自己的 MRO 取**类属性**"是两码事 ✓（元类那条走的是 `attribute_lookup` 里
            // 第 ①.1 段的专用分支 ✓，不经此处 ✓）。
            if instance.is_type_object(object) {
                return Ok(Attribute::Value(found));
            }
            return Ok(Attribute::Method {
                function: found,
                this: object,
            });
        }
        // **`staticmethod`／`classmethod` 的取用**（第 303 轮修 `P3-25` ✗）：本层这两个包装对象
        // **自带 `__get__`** ✗（描述符协议那一格还没接 ✓）⇒ 先前落到最后那条
        // `Attribute::Value(found)` ⇒ `Q.s` 拿到的是**包装对象本身** ✗ ⇒ 调用报
        // `'staticmethod' object is not callable` ✗（参照正常 ✓）。这里按参照语义直接拆开 ✓：
        // - `staticmethod` ⇒ 交回**被包的函数** ✓（类访问与实例访问一样 ✓）；
        // - `classmethod` ⇒ 走内部"绑定方法"形态 ✓，`this` ＝ **那个类** ✓
        //   （`Q.c()` ⇒ `c(Q)` ✓，等价于参照的 `classmethod.__get__` ✓；
        //    第 298 轮 `__prepare__` 那处手工取 `ClassMethodObject::function` 的绕行可留可换 ✓）。
        if Some(found_ty) == instance.hot_type(HotId::StaticMethod) {
            // SAFETY: 类型身份刚确认 ⇒ `StaticMethodObject` 载荷；借出的函数由它持有。
            let inner =
                unsafe { &*found.as_ptr().cast::<crate::builtin_objects::StaticMethodObject>() }
                    .function();
            // SAFETY: 借用要变成调用方那份。
            unsafe { instance.incref_object(inner.as_ptr()) };
            return Ok(Attribute::Value(inner));
        }
        if Some(found_ty) == instance.hot_type(HotId::ClassMethod) {
            // SAFETY: 类型身份刚确认 ⇒ `ClassMethodObject` 载荷。
            let inner =
                unsafe { &*found.as_ptr().cast::<crate::builtin_objects::ClassMethodObject>() }
                    .function();
            // `Attribute::Method.this` 与 `object` 同型 ⇒ 直接交（`target` 就是那两个之一 ✓）。
            return Ok(Attribute::Method {
                function: inner,
                this: if instance.is_type_object(object) {
                    object
                } else {
                    object_type.cast::<Header>()
                },
            });
        }
        // **绑定方法（`method`）的 dunder 转发给它的函数**（第 312 轮）：`C().m.__module__`
        // 参照给的是**函数**的那个值 ✓ ⇒ 这里把 `__module__`／`__qualname__`／`__name__` 一类
        // 直接转给 `MethodObject.function` ✓（`Lib/_collections_abc.py` 一族要它 ✓）。
        if instance.type_of(object) == instance.hot_type(HotId::Method).expect("method 已登记")
            && matches!(name, "__module__" | "__qualname__" | "__name__" | "__doc__" | "__code__" | "__defaults__")
        {
            // SAFETY: 类型身份刚确认 ⇒ `MethodObject` 载荷。
            let method = unsafe { &*object.as_ptr().cast::<crate::builtin_objects::MethodObject>() };
            let found = instance.attribute_optional_of(method.function(), name)?;
            let Some(value) = found else {
                return Err(instance.raise_builtin_error(
                    "AttributeError",
                    &format!("'method' object has no attribute '{name}'"),
                ));
            };
            return Ok(Attribute::Owned(value));
        }
        // **类型字典里的原生方法在实例上要绑定**（第 309 轮）：`C().__hash__()` 先前拿到的是
        // **未绑定**的原生 ✗ ⇒ 调用报 `descriptor '__hash__' needs an argument` ✗。
        // 与函数那条同款 ✓（类型访问仍不绑定 ✓ —— `C.__hash__` 给的就是未绑定的那个 ✓）。
        if found_ty == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记")
            && !instance.is_type_object(object)
        {
            return Ok(Attribute::Method {
                function: found,
                this: object,
            });
        }
        // **描述符协议 `__get__`** ✓（第 192 轮）：类型字典里找到的东西若**自带 `__get__`** ⇒ **调它** ✓
        //   （`C().x` ⇒ `__get__(实例, C)` ✓；`C.x` ⇒ `__get__(None, C)` ✓）。
        //   **函数不走这里** ✗（上面那支已处理绑定 ✓）；`builtin_function_or_method` 同理 ✗
        //   —— `Lib/` 里方法遍地都是 ✓，别把它们的绑定路径抢了 ✗。
        if found_ty != instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记") {
            if let Some(get) = instance.type_lookup(found_ty, "__get__") {
                // `self` 实参：实例给**实例本身** ✓；类型对象给 `None` ✓（参照口径 ✓）。
                let this = if instance.is_type_object(object) {
                    instance.retain(instance.singletons().none())
                } else {
                    instance.retain(object)
                };
                let owner = lookup_type.expect("上面判过 lookup_type 非空");
                // SAFETY: owner 是类型对象（上面的分支保证 ✓）。
                let owner_object = owner.cast::<Header>();
                instance.retain(owner_object);
                let result = crate::executor::call_callable(
                    instance,
                    get,
                    Some(found),
                    vec![this, owner_object],
                    Vec::new(),
                    0,
                )?;
                return Ok(Attribute::Value(result));
            }
        }
        return Ok(Attribute::Value(found));
    }

    // **`type.__prepare__()`**（round 82）：参照里默认元类也有 `__prepare__` ——
    // `type.__prepare__()` 给空 `dict` ✓（`test_metaclass` 的 doctest 钉住；元类里
    // `super().__prepare__(*args, **kwds)` 也走它 ✓）。参数一律忽略 ✓（参照同款 ✓）。
    if name == "__prepare__" && instance.is_type_object(object) {
        let method_type = instance.hot_type(HotId::BuiltinFunctionOrMethod)
            .expect("builtin_function_or_method 在引导期已登记");
        let native = instance
            .alloc(crate::builtin_objects::BuiltinFunctionObject::new(
                method_type,
                "__prepare__",
                core::cell::Cell::new(type_prepare_native),
            ))
            .into_raw()
            .cast::<Header>();
        // SAFETY: 绑定方法要自己那份 `self`（`OM-16`）。
        unsafe { instance.incref_object(object.as_ptr()) };
        let bound = instance.alloc(MethodObject::new(
            instance.hot_type(HotId::Method).expect("method 已登记"),
            native,
            object,
        ));
        return Ok(Attribute::Owned(bound.into_raw().cast::<Header>()));
    }

    // **`type.mro()`** ✓（第 722 轮）：参照里类对象有 `mro()`（返回**列表** ✓ —— 与 `__mro__`
    // 那个元组属性不同 ✓）。`Lib/email/_policybase.py:113` 的 `base.mro()` 与 `Lib/abc.py`
    // 一族都要它 ✗ ⇒ 先前 `'ABCMeta' object has no attribute 'mro'` 把 email 一族压在下面 ✓。
    if name == "mro" && instance.is_type_object(object) {
        // **元类自己覆写了 `mro` 就用它** ✓（round 85）：参照的 `C.mro()` 走 `type(C).__mro__`
        // 里查到的 `mro` 描述符 ⇒ 自定义元类（`class Meta(type): def mro(cls): …`）的覆写生效 ✓
        //（`test_metaclass` 的 `WeirdClass` doctest 钉住：`Meta.mro` 返回 `(cls, Base, object)` ⇒
        // `WeirdClass.value` 沿 Base 取到 ✓）。先找元类字典里的**自定义**实现（`type` 自己那份是本层
        // 特殊名实现的、不在字典里 ✓）。
        let metaclass = instance.type_of(object);
        if let Some((owner, custom)) = instance.type_lookup_owner(metaclass, "mro") {
            if owner == metaclass {
                return Ok(Attribute::Method {
                    function: custom,
                    this: object,
                });
            }
        }
        let method_type = instance.hot_type(HotId::BuiltinFunctionOrMethod)
            .expect("builtin_function_or_method 在引导期已登记");
        let native = instance
            .alloc(crate::builtin_objects::BuiltinFunctionObject::new(
                method_type,
                "mro",
                core::cell::Cell::new(type_mro_native),
            ))
            .into_raw()
            .cast::<Header>();
        // **文本签名**（round 87）：`inspect.signature(C.mro)` 参照里是 `()`（`($self, /)` 去掉绑定
        // 首参）✓ —— `rlcompleter` 的 `CompleteMe.mro()` 期望靠它（否则给 `None.mro(` ✗）。
        instance.set_text_signature(native, "($self, /)");
        // SAFETY: 绑定方法要自己那份 `self`（`OM-16`）。
        unsafe { instance.incref_object(object.as_ptr()) };
        let bound = instance.alloc(MethodObject::new(
            instance.hot_type(HotId::Method).expect("method 已登记"),
            native,
            object,
        ));
        return Ok(Attribute::Owned(bound.into_raw().cast::<Header>()));
    }

    // **`type.__subclasses__()`** ✓（第 722 轮）：`Lib/_py_abc.py:132` 的 ABC 递归子类检查要它 ✗
    //（先前缺 ⇒ `issubclass`／`isinstance` 一旦走 ABC 元类钩子就 `AttributeError` ⇒
    //  **ABC 虚拟子类注册**整条失效 ✓）。做法：按**直接基类**反查注册表 ✓。
    if name == "__subclasses__" && instance.is_type_object(object) {
        let method_type = instance.hot_type(HotId::BuiltinFunctionOrMethod)
            .expect("builtin_function_or_method 在引导期已登记");
        let native = instance
            .alloc(crate::builtin_objects::BuiltinFunctionObject::new(
                method_type,
                "__subclasses__",
                core::cell::Cell::new(type_subclasses_native),
            ))
            .into_raw()
            .cast::<Header>();
        // SAFETY: 绑定方法要自己那份 `self`（`OM-16`）。
        unsafe { instance.incref_object(object.as_ptr()) };
        let bound = instance.alloc(MethodObject::new(
            instance.hot_type(HotId::Method).expect("method 已登记"),
            native,
            object,
        ));
        return Ok(Attribute::Owned(bound.into_raw().cast::<Header>()));
    }

    // **元类那一层** ✓（第 232 轮）：对象是**类**时，属性还要到**它的元类型**的 MRO 上找 ✓
    //（参照 `type.__getattribute__` 的顺序 ✓）—— `SomeABC.register(...)` 正是这一支 ✓。
    // 先前只在"**类自己的 MRO**"上找 ✗ ⇒ 报 `'ABCMeta' object has no attribute 'register'` ✗
    //（`_collections_abc.py:321` 的 `Iterator.register(bytearray_iterator)` 就卡在这 ✓）。
    if instance.is_type_object(object) {
        let object_type = instance.type_of(object);
        if let Some(found) = instance.type_lookup(object_type, name) {
            // 元类型上的**函数** ⇒ 绑到**类本身** ✓（`self` ＝ 那个类 ✓，与实例方法同款 ✓）。
            if instance.type_of(found) == instance.hot_type(HotId::Function).expect("function 已登记") {
                return Ok(Attribute::Method {
                    function: found,
                    this: object,
                });
            }
            // **元类上的普通描述符**（非数据描述符，如 `property` 以外的 `__get__` 实现）✓：
            // 走 `__get__(None, 类)` ✓（第 411 轮，task-22 G6 ✓；先前的数据描述符那条已在
            // ①.1.5 处理 ✓，这里兜住"只有 `__get__`、没有 `__set__`"的形态 ✓）。
            // SAFETY: found 由类型字典持有。
            let found_ty = unsafe { found.as_ref() }.ty();
            if found_ty != instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记")
                && found_ty != instance.hot_type(HotId::Function).expect("function 已登记")
            {
                if let Some(get) = instance.type_lookup(found_ty, "__get__") {
                    // 同 `type_getattro`：`__get__(类本身, 元类)` ✓。
                    instance.retain(object);
                    let metaclass_object = object_type.cast::<Header>();
                    instance.retain(metaclass_object);
                    let result = crate::executor::call_callable(
                        instance,
                        get,
                        Some(found),
                        vec![object, metaclass_object],
                        Vec::new(),
                        0,
                    )?;
                    return Ok(Attribute::Value(result));
                }
            }
            return Ok(Attribute::Value(found));
        }
    }

    // **每个类型／实例都有 `__doc__`** ✓（第 288／722 轮）：类型字典里没有（＝没写文档串）时是 `None` ✓
    //（参照口径 ✓；`Lib/io.py:72` 一进门就读 `_io._IOBase.__doc__` ✗ ——
    // 先前这里直接抛 `'type' object has no attribute '__doc__'` ✗）。
    // **实例**上也要能落到**类型的** `__doc__` ✓（第 722 轮 ✓）：`'x'.__doc__` 参照给 `str` 的文档串 ✓，
    // 而 `Lib/email/_policybase.py:112` 的 `attr.__doc__`（`attr` 是**字符串类属性** ✓）正靠它 ✗
    // ⇒ 先前 `'str' object has no attribute '__doc__'` 把 `_policybase`／message／parser／policy／mime.* 压在下面 ✓。
    if name == "__doc__" {
        if instance.is_type_object(object) {
            return Ok(Attribute::Value(instance.singletons().none()));
        }
        // SAFETY: object 是存活对象。
        let doc_type = unsafe { object.as_ref() }.ty();
        if let Some(found) = instance.type_lookup(doc_type, "__doc__") {
            return Ok(Attribute::Owned(instance.retain(found)));
        }
        return Ok(Attribute::Value(instance.singletons().none()));
    }

    // **`AB-73`／`AB-75`**：宿主对象的**属性回退钩子**——普通规则（类型字典/数据描述符/
    // 实例字典/内建 `getattr` 槽）**全未命中**才到这里。入口统一（自身条目 → 类型态条目）且
    // 有错误通道：`Err` 原样上抛（宿主错误不得静默回退成 `AttributeError`），`Ok(None)` 继续
    // 默认（最终 `AttributeError`）。
    if let Some(value) = instance.host_object_getattr(object, name)? {
        return Ok(Attribute::Owned(value));
    }

    // 实测消息：`'int' object has no attribute 'nope'`（类型名取自对象的类型）
    // SAFETY: object 是存活对象。
    let type_name = unsafe { object.as_ref().ty().as_ref() }.name();
    // **属性缺失的现场诊断** ✓（第 345 轮，门控 `PYAWA_ATTR_MISS_DEBUG=1`）：打印名字／对象的类型名／
    // 当前 Python 现场 ✓ —— **从 Rust 侧打** ✓，因为本会话已两次见到"改 Python 语句就换墙"✗（观察者效应 ✓）。
    if crate::diag::flag_site!("PYAWA_ATTR_MISS_DEBUG") {
        // **额外带上"接收者是谁"** ✓（第 725 轮）：`module` 缺属性时打它的 `__name__` ＋ 地址 ✓
        // —— 诊断"名字随堆布局变"那一类（拿到的是**哪个** module ✓）。
        let extra = if type_name == "module" {
            let module_name = crate::mounted_instance_dict(instance, object)
                .and_then(|dict| instance.dict_get(dict, "__name__"))
                .and_then(|value| instance.text_of(value).map(|text| text.to_owned()))
                .unwrap_or_else(|| "?".to_owned());
            format!(" module={module_name} addr={:p}", object.as_ptr())
        } else {
            String::new()
        };
        let frame_info = instance
            .current_frame()
            .map(|frame| {
                // SAFETY: 当前帧由执行器守卫持有，存活。
                let frame = unsafe { &*frame.as_ptr().cast::<crate::frame::Frame>() };
                let file = frame
                    .code()
                    .map(|code| unsafe { &*code.as_ptr().cast::<crate::code::CodeObject>() })
                    .map(|code| format!("{}:{}", code.filename(), code.firstlineno()))
                    .unwrap_or_else(|| "?".to_owned());
                let module = instance
                    .current_globals()
                    .and_then(|globals| instance.dict_get(globals, "__name__"))
                    .and_then(|value| instance.text_of(value).map(|text| text.to_owned()))
                    .unwrap_or_default();
                format!(" file={file} frame_module={module}")
            })
            .unwrap_or_default();
        eprintln!(
            "[attr_miss] name={name} type={type_name} site={}{extra}{frame_info}",
            instance.current_site()
        );
    }
    // **内建 `list` 类型对象的未绑定方法描述符**（round 152）：`list.__len__(a)`／
    // `list.append(a, x)` 是参照的 method_descriptor 用法 ✓；本层实现放在 `list_getattr` 槽里
    // （实例可绑 ✓、类型对象取不到 ✗）⇒ 这里对**注册的 `list` 类型**造一个"未绑定描述符"
    // （名字带 `descriptor:` 前缀，`call_callable` 会把首参当 `self` ✓）。
    if instance.is_type_object(object) {
        if instance.hot_type(HotId::List).is_some_and(|list_type| list_type.cast::<Header>() == object) {
            if let Some(handler) = crate::builtin::list::list_method_handler(name) {
                let method_type = instance.hot_type(HotId::BuiltinFunctionOrMethod)
                    .expect("builtin_function_or_method 在引导期已登记");
                let display: &'static str =
                    Box::leak(format!("descriptor:list.{name}").into_boxed_str());
                let native = instance
                    .alloc(crate::builtin_objects::BuiltinFunctionObject::new(
                        method_type,
                        display,
                        core::cell::Cell::new(handler),
                    ))
                    .into_raw()
                    .cast::<Header>();
                return Ok(Attribute::Owned(native));
            }
        }
    }

        Err(raise_builtin(
        instance,
        "AttributeError",
        &format!("'{type_name}' object has no attribute '{name}'"),
    ))
}

/// **`OM-11` 的 `getattr` 语义**（`pa_getfield` 用）：对象 ＋ 名字 ⇒ **新引用**。
pub fn attribute_read(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Result<NonNull<Header>, ExecError> {
    // 先走属性通道（`TS-44`：类型字典的同名 dunder 优先，实例字典不参与）
    match attribute_lookup(instance, object, name) {
        Ok(Attribute::Owned(value)) => Ok(value),
        Ok(Attribute::Value(value)) => {
            // SAFETY: 值由字典持有，存活。
            unsafe { instance.incref_object(value.as_ptr()) };
            Ok(value)
        }
        Ok(Attribute::Method { function, this }) => {
            // 取到方法：按 `OM-11` 给"函数 ＋ self"的绑定方法对象（与 `LOAD_ATTR` 无方法位同款）
            // SAFETY: 两者都存活。
            unsafe {
                instance.incref_object(function.as_ptr());
                instance.incref_object(this.as_ptr());
            }
            let bound = instance.alloc(MethodObject::new(
                instance.hot_type(HotId::Method).expect("method 已登记"),
                function,
                this,
            ));
            Ok(bound.into_raw().cast::<Header>())
        }
        Err(error) => Err(error),
    }
}

/// **"探针式"查属性**（round 77 真 bug 修 ✗）：找不到（任何异常）都给 `None`，**并把异常的引用还掉**。
///
/// 动因：本层多处 `if let Ok(found) = attribute_lookup(...)` ✗ —— `Err(Raised)` 里那份异常引用
/// 被**直接丢弃** ⇒ 每探一次泄漏一个"异常＋回溯＋帧"（实测 `get_attribute_with_protocol` 一族的
/// 探针是 `test_weakref` 里 live 涨到 15.7 万的主因 ✓：`check_len_race` 99 轮 × 每轮几十次探针）。
/// `attribute_optional` 也有同款隐患（它只放了 `Err` 那份、`pending_exception` 槽那份要一并摘 ✓）。
pub(crate) fn attribute_lookup_swallowing(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Option<Attribute> {
    match attribute_lookup(instance, object, name) {
        Ok(found) => Some(found),
        Err(ExecError::Raised { exception }) => {
            // **RAII 后一处真相**：`discard` ＝ 旧 `discard_raised`（还 `Err` 那份；
            // `pending` 槽若仍是它则清槽并还槽里那份）。
            exception.discard();
            None
        }
        Err(_) => None,
    }
}

/// **取属性但不报错**：找不到（`AttributeError`）给 `None`，别的异常照上抛。
///
/// 给 `GET_ITER` 的 `__iter__` 探测、`advance` 的 `__next__` 探测用——那两处要区分
/// "没有这个 dunder"（走别的路径或报实测消息）与"用户代码自己抛了异常"（上抛）。
pub fn attribute_optional(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Result<Option<NonNull<Header>>, ExecError> {
    match attribute_read(instance, object, name) {
        Ok(value) => Ok(Some(value)),
        Err(ExecError::Raised { exception }) => {
            // SAFETY: exception 是存活对象。
            let ty = unsafe { exception.get().as_ref() }.ty();
            if instance.is_subtype(ty, instance.hot_type(HotId::AttributeError).expect("AttributeError 已登记")) {
                // **RAII 后一处真相**：`discard` ＝ 旧 `discard_raised`（还 `Err` 那份；
                // `pending` 槽若仍是它则清槽并还槽里那份）——`hasattr` 一族探针不再钉死异常链。
                exception.discard();
                Ok(None)
            } else {
                Err(ExecError::Raised { exception })
            }
        }
        Err(other) => Err(other),
    }
}

/// **`OM-11` 的 `setattr` 语义**（`pa_setfield` 用）：对象 ＋ 名字 ＋ 值（值为**借用**）。
/// **`f_trace` 写到帧上时维护"本地追踪开关"**（round 181）：`execute` 主循环每条指令只读
/// 一个 `Cell<bool>` ✓（否则每条指令查挂载字典 ⇒ 热路径变慢 ✗）。`attribute_write` 与
/// `Instance::set_attribute_with_protocol` 两处入口都调它（一处真相 ✓）。
pub(crate) fn maintain_frame_trace(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
    value: NonNull<Header>,
) {
    if name != "f_trace" {
        return;
    }
    let Some(frame_type) = instance.hot_type(HotId::Frame) else {
        return;
    };
    if instance.type_of(object) != frame_type {
        return;
    }
    // SAFETY: 类型刚确认是 frame，对象存活。
    let frame = unsafe { &*object.as_ptr().cast::<crate::frame::Frame>() };
    let enabled = value != instance.singletons().none()
        && attribute_lookup_swallowing(instance, value, "__call__").is_some();
    frame.set_trace_active(enabled);
}

pub fn attribute_write(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
    value: NonNull<Header>,
) -> Result<(), ExecError> {
    // **`f_trace` 写到帧上时顺手维护"本地追踪开关"**（round 181）：`execute` 主循环每条指令
    // 只读一个 `Cell<bool>` ✓（否则要每条指令查挂载字典 ⇒ 热路径变慢 ✗）。
    maintain_frame_trace(instance, object, name, value);
    // SAFETY: 调用方保证 value 存活；属性表要自己那份。
    unsafe { instance.incref_object(value.as_ptr()) };
    instance_attribute_set(instance, object, name, value, 0)
}

/// **特殊方法**（`__iter__`／`__len__`／`__contains__` 一族）的查找 ✓（第 410 轮，task-21 G4 同族 ✓）。
///
/// 参照口径：特殊方法只按 **`type(obj).__mro__`** 找 ✓（**类对象**就是按**元类** MRO ✓），
/// **绝不**落到对象自己的类字典 ✗。先前 `iter_value` 走普通属性通道 ✗ ⇒ 迭代**类对象**时
/// 命中的是类体里的**实例方法** ✓（真 `enum.py` 的 `Flag.__iter__`：`self._value_` ✗ ⇒
/// `AttributeError: 'EnumType' object has no attribute '_value_'` ✓）。
pub(crate) fn attribute_lookup_special(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Result<Attribute, ExecError> {
    if !instance.is_type_object(object) {
        return attribute_lookup(instance, object, name);
    }
    let metaclass = instance.type_of(object);
    match instance.type_lookup(metaclass, name) {
        // 调用方按"以 object 为 self"调用（与 `Attribute::Value` 的既有约定一致 ✓）
        Some(found) => Ok(Attribute::Value(found)),
        None => {
            let kind = instance.type_name(instance.type_of(object));
            Err(instance.raise_builtin_error(
                "AttributeError",
                &format!("'{kind}' object has no attribute '{name}'"),
            ))
        }
    }
}

