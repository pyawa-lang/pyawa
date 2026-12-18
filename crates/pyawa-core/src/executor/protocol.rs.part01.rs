use crate::HotId;
use crate::executor::{line_at_offset, render_label, set_items_of, type_name_of};
use crate::executor::Attribute;
use crate::builtin_objects::AttributeObject;
use crate::code::CodeObject;
use crate::builtin_objects::DictObject;
use crate::executor::ExecError;
use crate::frame::Frame;
use crate::header::Header;
use crate::instance::Instance;
use crate::builtin_objects::ListObject;
use core::ptr::NonNull;
use core::cell::RefCell;
use crate::builtin_objects::TupleObject;
use crate::type_object::TypeObject;
use crate::executor::arithmetic_public;
use crate::executor::attribute_lookup;
use crate::executor::call_callable;
use crate::executor::call_object_method;
use crate::executor::concat_public;
use crate::executor::contains;
use crate::executor::is_type_object;
use crate::executor::opcode_of;
use crate::executor::raise_builtin;
use crate::executor::release;
use crate::executor::sequence_items;
use crate::executor::set_operation;
use crate::executor::subscript_get;
use crate::executor::unsupported_operand;
use crate::executor::values_equal_public;


/// 把一个整数压栈（**任意精度**，`TS-45`）：单例表覆盖到的走单例（`OM-23`），
/// 其余交给 `Instance::new_int` 分配。
///
/// 早先这里要求"必须是单例"，于是 `x = 200 + 100`（结果 300 不在单例表里）与
/// `x = 9223372036854775807`（字面量）都会报 `IntOutOfRange`——那是 `P1-11` 之前的
/// i64／单例假设残留，2026-10-02 由新加的 `big_int_add` 对拍语料**抓出来**的。
pub(crate) fn push_int(instance: &Instance, frame: &Frame, value: i64) -> Result<(), ExecError> {
    if let Some(tag) = crate::TaggedValue::try_small_int(value) {
        return frame.push_tagged(tag).map_err(Into::into);
    }
    let raw = instance.new_int(value);
    crate::executor::runtime::push_owned(instance, frame, raw)
}

/// 造一个切片对象：**一律经 `slice` 类型的构造槽**（`OM-11` 的 `new` 槽）——
/// 字段校验、`None` 的含义、失败消息全都跟着 `slice(...)` 那条路走（**一处真相**）。
pub(crate) fn build_slice(
    instance: &Instance,
    arguments: &[NonNull<Header>],
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    let slice_type = instance.hot_type(HotId::Slice).expect("slice 已登记");
    let callable = instance.type_value(slice_type);
    match crate::executor::call_value(instance, callable, arguments, &[]) {
        Ok(slice) => Ok(slice),
        Err(ExecError::Unsupported { .. }) => Err(ExecError::Unsupported {
            opcode,
            what: "BUILD_SLICE／BINARY_SLICE 的实参形态还没接线",
        }),
        Err(error) => Err(error),
    }
}

/// 在**映射**（`dict`）里按名字查一项（**新引用**交给调用方；没查到给 `None`）。
pub(crate) fn lookup_in_mapping(
    instance: &Instance,
    mapping: NonNull<Header>,
    name: &str,
) -> Option<NonNull<Header>> {
    // **哈希索引查**（round 250 性能，A2-5）：先前 `find_live_position` 对**每个**全局/内建名
    // 都线性扫整个映射 ✗（`str_matches_public` 因此进热榜）。`dict_get` 走 `hash_text`＋桶 ✓。
    let value = instance.dict_get(mapping, name)?;
    // **借用**：value 由字典持有 ✓（`P3-41` round 43 修 ✗）：先前这里 **incref** 而
    // 调用点一律 `push(instance, frame, value)`（`push` 自己会 `own()` 再加一份 ✓）⇒
    // **每次名字加载漏一份引用** ⇒ 对象永不释放（实测 `c = a` 循环 100 次 ⇒ `a` 的 refcount +100；
    // `test_weakref` 因此把 70000 个 `DummyKey`／`DummyValue` 全留在堆上、GC 日志 `freed≈0`、
    // `live` 涨到 66.7 万 ⇒ 单次 `gc.collect` 372 ms ⇒ 整文件超时 ✗）。
    // 改成借用后：调用点 `push` 照旧（它自己 retain ✓）、需要自己那份的地方显式 `incref` ✓
    //（`LOAD_ASSERTION_ERROR` 那格本来就是这么写的 ✓）。
    Some(value)
}

/// 对象的属性字典（只有带 [`crate::HAS_INSTANCE_DICT`] 的实例才有）。
pub(crate) fn instance_attributes(instance: &Instance, object: NonNull<Header>) -> Option<NonNull<Header>> {
    // SAFETY: object 是存活对象。
    let header = unsafe { object.as_ref() };
    let ty = header.ty();
    // SAFETY: ty 由注册表持有。
    let type_object = unsafe { ty.as_ref() };
    if type_object.type_flags() & crate::HAS_INSTANCE_DICT == 0 {
        return None;
    }
    // **类型对象**：它的"实例字典"就是它的**命名空间** ✓（`TypeObject.dict` ✓，**一处真相** ✓）。
    //
    // **第 201 轮真 bug 的落点** ✗：元类型（`type`）曾被错置"内联实例字典"位 ✗ ⇒ 于是把
    // `TypeObject` 当 `AttributeObject` 读 ✗ ⇒ 取出来的字典指针是**垃圾**（实测 `0x6` ✓）⇒
    // `Lib/os.py` 一类**一取类属性就段错误** ✗（且随堆布局时隐时现 ✓）。
    if instance.is_type_object(object) {
        // SAFETY: 刚判过它是类型对象 ⇒ 头部就在同一地址上。
        return unsafe { &*object.as_ptr().cast::<crate::TypeObject>() }.dict();
    }
    if type_object.has_inline_instance_dict() {
        // SAFETY: 这一位保证载荷就是 AttributeObject。
        return unsafe { &*object.as_ptr().cast::<AttributeObject>() }.attributes();
    }
    // **OM-14**：固定布局的实例（宿主／子类）把字典另行挂在头部那一格上
    header.instance_dict()
}

/// **取或惰性创建**实例字典（`OM-14`：参照实现里 `obj.__dict__` 一读就给出 `{}`）。
///
/// 返回**借用**（由实例持有）；类型不带实例字典时给 `None`（调用方按缺属性报错）。
pub fn mounted_instance_dict(instance: &Instance, object: NonNull<Header>) -> Option<NonNull<Header>> {
    if let Some(mapping) = instance_attributes(instance, object) {
        return Some(mapping);
    }
    // SAFETY: object 是存活对象。
    let header = unsafe { object.as_ref() };
    let ty = header.ty();
    // SAFETY: ty 由注册表持有。
    let type_object = unsafe { ty.as_ref() };
    if type_object.type_flags() & crate::HAS_INSTANCE_DICT == 0 {
        return None;
    }
    let created = instance
        .alloc(DictObject::new(
            instance.hot_type(HotId::Dict).expect("dict 已登记"),
            RefCell::new(Vec::new()),
        ))
        .into_raw()
        .cast::<Header>();
    if type_object.has_inline_instance_dict() {
        // SAFETY: 这一位保证载荷就是 `AttributeObject`；`set_attributes` 接手新引用。
        let previous = unsafe { &*object.as_ptr().cast::<AttributeObject>() }
            .set_attributes(Some(created));
        debug_assert!(previous.is_none(), "上面确认过还没有字典");
        let _ = previous;
    } else {
        header.store_instance_dict(created);
    }
    Some(created)
}

/// 往实例的属性字典里写一项（`value` 是**新引用**，由字典接手；旧值被释放）。
pub fn instance_attribute_set(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
    value: NonNull<Header>,
    opcode: u8,
) -> Result<(), ExecError> {
    // **异常对象的"计算属性"写入校验**（round 239）：参照里 `args`／`__cause__`／`__context__` 都是
    // **属性**（不是实例字典项 ✓），且各有类型校验 ✓；先前一律当普通属性写进实例字典 ✗ ⇒
    // `e.args = 1`／`e.__cause__ = 1` 静默成功 ✗（`test_exceptions.ExceptionTests.test_invalid_setattr` ✓）。
    // SAFETY: object 是存活对象。
    let object_ty = unsafe { object.as_ref() }.ty();
    if crate::executor::values::is_exception_type(instance, object_ty) {
        // **载荷形状核验**（round 239）：只有真正的 `ExceptionObject` 布局才能碰载荷
        //（`binascii.Error` 一类**用户建类**的异常子类可能走通用分配 ⇒ 强转读垃圾 ⇒ SIGSEGV ✗）。
        let is_exception_payload = unsafe { object_ty.as_ref() }.instance_size()
            == core::mem::size_of::<crate::builtin_objects::ExceptionObject>();
        if !is_exception_payload && crate::diag::flag_site!("PYAWA_EXC_PAYLOAD_DEBUG") {
            eprintln!("[dbg] non-payload exception name={name}");
        }
        if is_exception_payload {
        match name {
            "args" => {
                // 参照：`args` 接受**任意可迭代对象**并转成 tuple ✓（不可迭代 ⇒ `TypeError: 'int'
                // object is not iterable` ✓，由 `iter_object` 的原话给出 ✓）。
                let items: Vec<NonNull<Header>> = if let Some(items) = instance.tuple_items(value) {
                    items.iter().map(|item| instance.retain(*item)).collect()
                } else {
                    let iterator = instance.iter_object(value)?;
                    let mut items = Vec::new();
                    loop {
                        match instance.advance_iterator(iterator) {
                            Ok(Some(item)) => items.push(item),
                            Ok(None) => break,
                            Err(error) => {
                                instance.release(iterator);
                                return Err(error);
                            }
                        }
                    }
                    instance.release(iterator);
                    items
                };
                // SAFETY: 类型身份已确认，载荷是 `ExceptionObject`。
                let payload = unsafe { &*object.as_ptr().cast::<crate::builtin_objects::ExceptionObject>() };
                let old = payload.replace_args(items);
                for item in old {
                    instance.release(item);
                }
                if let Some(tuple) = payload.take_args_tuple() {
                    instance.release(tuple);
                }
                return Ok(());
            }
            "__cause__" | "__context__" => {
                // SAFETY: 类型身份已确认，载荷是 `ExceptionObject`。
                let payload = unsafe { &*object.as_ptr().cast::<crate::builtin_objects::ExceptionObject>() };
                let is_none = value == instance.singletons().none();
                // SAFETY: value 是存活对象。
                let value_ty = unsafe { value.as_ref() }.ty();
                let base = instance.hot_type(HotId::BaseException)
                    .expect("BaseException 在引导期已登记");
                if !is_none && !instance.is_subtype(value_ty, base) {
                    let word = if name == "__cause__" { "cause" } else { "context" };
                    return Err(raise_builtin(
                        instance,
                        "TypeError",
                        &format!("exception {word} must be None or derive from BaseException"),
                    ));
                }
                // 调用方给的是**借用** ⇒ payload 要自己那份。
                // SAFETY: value 存活。
                unsafe { instance.incref_object(value.as_ptr()) };
                let old = if name == "__cause__" {
                    payload.set_cause(if is_none { None } else { Some(value) })
                } else {
                    payload.set_context(if is_none { None } else { Some(value) })
                };
                if let Some(old) = old {
                    // SAFETY: 被顶下来的那份由本函数消费。
                    unsafe { instance.release_object(old.as_ptr()) };
                }
                return Ok(());
            }
            _ => {}
        }
        }
    }

    // **数据描述符 `__set__`** ✓（第 192 轮）：类型 MRO 上若有 `__set__` ⇒ **调它** ✓
    //   —— 数据描述符**优先于实例字典** ✓（`__dict__` 本身另走下面那条 ✓，这里跳过 ✓）。
    if name != "__dict__" {
        // SAFETY: object 是存活对象。
        let object_type = unsafe { object.as_ref() }.ty();

        if let Some(found) = instance.type_lookup(object_type, name) {
            // SAFETY: found 由类型字典持有。
            let found_ty = unsafe { found.as_ref() }.ty();
            if let Some(setter) = instance.type_lookup(found_ty, "__set__") {
                let this = instance.retain(object);
                instance.retain(value);
                let returned = call_callable(
                    instance,
                    setter,
                    Some(found),
                    vec![this, value],
                    Vec::new(),
                    opcode,
                )?;
                release(instance, returned);
                return Ok(());
            }
        }
    }

    // **类型对象**：属性写进它的**命名空间** ✓（与 `instance_attributes` 同款口径 ✓，**一处真相** ✓）。
    if instance.is_type_object(object) {
        if name == "__dict__" {
            if unsafe { value.as_ref() }.ty() != instance.hot_type(HotId::Dict).expect("dict 已登记") {
                unsafe { instance.release_object(value.as_ptr()) };
                // SAFETY: value 是存活对象。
                let value_type = unsafe { value.as_ref() }.ty();
                // SAFETY: 类型名由注册表持有。
                let value_type_name = unsafe { value_type.as_ref() }.name();
                let message = format!("__dict__ must be set to a dictionary, not a '{value_type_name}'");
                return Err(raise_builtin(instance, "TypeError", &message));
            }
            // SAFETY: object 是类型对象。
            let type_object = unsafe { &*object.as_ptr().cast::<crate::TypeObject>() };
            // 先取出旧命名空间（**借用**，不要跨 `set_dict` 持借 ✓），再把新的一份交出去 ✓。
            let previous = type_object.dict();
            type_object.set_dict(Some(value));
            if let Some(previous) = previous {
                // SAFETY: 被顶下来的那份由本函数消费。
                unsafe { instance.release_object(previous.as_ptr()) };
            }
            return Ok(());
        }
        // **类型属性的写校验**（task-13 #d，把"没有 `getset.__set__`"的差距收窄到**存储**一处）：
        // 参照 3.14.4 实测——
        // - 静态（内建/扩展）类型的 `__name__`／`__qualname__`／`__module__` **不可写** ⇒
        //   `cannot set '<name>' attribute of immutable type '<类型名>'`（`type` 自己例外：它是 heap 型 ✓）；
        // - 用户类（heap type）的 `__name__`／`__qualname__` 只收 `str` ⇒
        //   `can only assign string to C.__name__, not 'int'`；`__module__` 不校验类型 ✓。
        // 读侧口径在 `Instance::type_name_value`／`type_qualname_value`（**一处真相**）。
        let target_type = object.cast::<crate::TypeObject>();
        let is_metatype = target_type == instance.metatype();
        if matches!(name, "__name__" | "__qualname__" | "__module__")
            && !is_metatype
            && !instance.is_user_type_object(target_type)
        {
            let current = instance.type_name_value(object);
            release(instance, value);
            return Err(raise_builtin(
                instance,
                "TypeError",
                &format!("cannot set '{name}' attribute of immutable type '{current}'"),
            ));
        }
        if name == "__name__" || name == "__qualname__" {
            if instance.text_of(value).is_none() {
                let actual = instance.type_name(instance.type_of(value));
                let current = instance.type_name_value(object);
                release(instance, value);
                return Err(raise_builtin(
                    instance,
                    "TypeError",
                    &format!("can only assign string to {current}.{name}, not '{actual}'"),
                ));
            }
        }
        let Some(namespace) = instance.type_namespace(object) else {
            release(instance, value);
            return Err(raise_builtin(instance, "TypeError", "类型对象没有命名空间"));
        };
        // **`__qualname__` 的存放位置**（task-13 #d）：参照 3.14 把它收进类型槽、类字典里没有这个
        // 公开键 ⇒ 本层存私有键（读侧 `Instance::type_qualname_value` 一处真相）；rename 后
        // `inspect.getattr_static` 仍能拿到 `type.__dict__` 的描述符。
        let storage_name = if name == "__qualname__" {
            crate::classes::TYPE_QUALNAME_KEY
        } else if name == "__name__" {
            // 同上：rename 覆盖值不进类字典（读侧 `Instance::type_name_value` 一处真相）。
            crate::classes::TYPE_NAME_KEY
        } else {
            name
        };
        // **哈希索引写**（round 250 性能，A2-5）：接管 `value`、原位替换/末尾插入 ✓。
        instance.dict_set_owned_by_name(namespace, storage_name, value);
        let _ = opcode;
        // 类字典变更必须作废方法 IC（kind=5 只存函数指针，不持引用）。
        instance.bump_type_version();
        return Ok(());
    }

    // **OM-14**：只有带实例字典的类型才收属性写入；否则报 `AttributeError`
    // （实测原话：`'dict' object has no attribute 'answer' and no __dict__ for setting new attributes`）
    // SAFETY: object 是存活对象。
    let header = unsafe { object.as_ref() };
    // SAFETY: ty 由注册表持有。
    let type_object = unsafe { header.ty().as_ref() };
    let has_instance_dict = type_object.type_flags() & crate::HAS_INSTANCE_DICT != 0;
    // **`__slots__` 强制**（round 147）：有槽名表 ⇒ 写非槽名要报参照原话
    // `'X' object has no attribute 'y' and no __dict__ for setting new attributes` ✓
    // （`test_descrtut` tut2 的 `a.x1 = 1` ✓；数据描述符那条在上面已先走 ✓）。
    // **只对用户定义类生效**（round 147 真 bug 修 ✗）：把这条用在**引擎内部对象**（异常／traceback
    // 一类，写属性是 `attach_traceback` 的内部动作）会触发"报错 → 挂 traceback → 又写属性 → 又报错"
    // 的**无限递归**（实测 gdb 栈 20+ 层 `instance_attribute_set → raise_builtin → attach_traceback` ✓）。
    let type_ptr = header.ty().cast::<crate::TypeObject>();
    // **判据换成"类型命名空间里有 `__slots__`"**（round 218）：`namedtuple` 是 `type()` 三参
    // 造的，不在"用户类"登记表里 ✗ ⇒ 先前 `is_user_type_object` 把它挡掉 ⇒ 只读属性限制失效
    // ✗（`p.x = 5` 能成功 ✓）。内建／引擎内部对象没有 `__slots__` 名字 ⇒ 不受影响 ✓。
    // SAFETY: type_ptr 由注册表持有、存活。
    let type_ref = unsafe { type_ptr.as_ref() };
    // **`__slots__` 检查缓存**（round 250 性能，A2-5）：答案在类型创建后不变 ⇒ 查一次记类型位 ✓
    //（先前**每次属性写**都要 `type_namespace`＋`dict_get("__slots__")`：哈希＋桶分配 ✗）。
    let declares_slots = match type_ref.slots_declaration() {
        Some(declared) => declared,
        None => {
            // **保留 `type_namespace` 的惰性创建副作用**（与旧口径一致 ✓）。
            let declared = instance
                .type_namespace(type_ptr.cast())
                .is_some_and(|namespace| instance.dict_get(namespace, "__slots__").is_some());
            type_ref.mark_slots_declaration(declared);
            declared
        }
    };
    if name != "__dict__" && declares_slots {
        if let Some(in_slot) = instance.type_slot_contains(type_ptr, name) {
            if !in_slot {
                release(instance, value);
                let message = format!(
                    "'{}' object has no attribute '{name}' and no __dict__ for setting new attributes",
                    type_object.name()
                );
                return Err(raise_builtin(instance, "AttributeError", &message));
            }
        }
    }
    // **`AB-73`／`AB-75`**：宿主对象的**属性回退写**——普通规则（类型数据描述符/`__slots__` 等）
    // 已处理完，默认实例字典写之前给宿主一次机会（自身条目 → 类型态条目，统一入口）。
    // `None`／`Ok(false)` ＝ 未处理（继续默认）；`Err` 原样上抛。
    if let Some(handled) = instance.host_object_setattr(object, name, Some(value))? {
        if handled {
            // 宿主已处理：传给它的那份值是**借用**（AB-15）⇒ 这里归还；
            // 写入本身由宿主负责（载荷归宿主逻辑管理，AB-58）。
            // SAFETY: value 是调用方交出的新引用。
            unsafe { instance.release_object(value.as_ptr()) };
            return Ok(());
        }
    }

    // **`obj.__dict__ = {…}`**（实测）：**整体替换**挂载的字典；值不是字典就是实测那条
    // `TypeError: __dict__ must be set to a dictionary, not a 'int'`。
    if name == "__dict__" && has_instance_dict {
        let is_dict = unsafe { value.as_ref() }.ty() == instance.hot_type(HotId::Dict).expect("dict 已登记");
        if !is_dict {
            // SAFETY: value 是调用方交出的新引用，这里消费掉。
            unsafe { instance.release_object(value.as_ptr()) };
            // SAFETY: value 是存活对象。
            let value_type = unsafe { value.as_ref() }.ty();
            // SAFETY: 类型名由注册表持有。
            let value_type_name = unsafe { value_type.as_ref() }.name();
            let message = format!("__dict__ must be set to a dictionary, not a '{value_type_name}'");
            return Err(raise_builtin(instance, "TypeError", &message));
        }
        let replaced = if type_object.has_inline_instance_dict() {
            // SAFETY: 这一位保证载荷就是 `AttributeObject`。
            unsafe { &*object.as_ptr().cast::<AttributeObject>() }.set_attributes(Some(value))
        } else {
            // SAFETY: 上面确认过这个实例带（另行挂载的）实例字典。
            let previous = header.take_instance_dict();
            header.store_instance_dict(value);
            previous
        };
        if let Some(previous) = replaced {
            // SAFETY: 被顶下来的那份由本函数消费。
            unsafe { instance.release_object(previous.as_ptr()) };
        }
        // **W3a**：实例字典整体替换 ⇒ 属性形状缓存（键位置）必须失效。
        instance.bump_type_version();
        return Ok(());
    }
    if !has_instance_dict {
        release(instance, value);
        let message = format!(
            "'{}' object has no attribute '{name}' and no __dict__ for setting new attributes",
            type_object.name()
        );
        return Err(raise_builtin(instance, "AttributeError", &message));
    }
    // **`OM-14`**：取或惰性创建（一处真相——`obj.__dict__` 一读就要给出 `{}`）
    let mapping = mounted_instance_dict(instance, object).expect("上面确认过这个类型带实例字典");
    // **哈希索引写**（round 250 性能，A2-5）：属性写不再线性扫实例字典 ✓。
    instance.dict_set_owned_by_name(mapping, name, value);
    let _ = opcode;
    Ok(())
}

/// 删掉实例属性字典里的一项（`DELETE_ATTR`；参照实现只删实例属性，不碰类型）。
pub fn instance_attribute_delete(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Result<(), ExecError> {
    instance_attribute_delete_inner(instance, object, name, false)
}

/// [`instance_attribute_delete`] 的**跳过"用户 `__delattr__` 优先"**版本（round 95）：
/// `object.__delattr__` 的默认实现要走到"删实例字典"这条底层路 ✓ —— 它本身已经处在
/// `__delattr__` 分派**之内** ✗，再问一次用户钩子就会**无限递归** ✗
/// （实测 `class A: def __delattr__(...): object.__delattr__(self, name)` ⇒ RecursionError ✗）。
pub(crate) fn instance_attribute_delete_default(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Result<(), ExecError> {
    instance_attribute_delete_inner(instance, object, name, true)
}

fn instance_attribute_delete_inner(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
    skip_user_hook: bool,
) -> Result<(), ExecError> {
    let missing = || {
        // SAFETY: object 是存活对象。
        let type_name = unsafe { object.as_ref().ty().as_ref() }.name();
        raise_builtin(
            instance,
            "AttributeError",
            &format!("'{type_name}' object has no attribute '{name}'"),
        )
    };
    // **用户 `__delattr__` 优先**（round 95）：参照里 `del obj.attr` = `type(obj).__delattr__(obj, name)` ✓
    // —— 先前直接删实例字典 ✗ ⇒ `unittest.mock` 的 `MagicMock.__delattr__`（清理 `_mock_children` 等）
    // 根本不被调 ⇒ `_mock_set_magics` 的 `delattr(self, entry)` 抛 `AttributeError: 'MagicMock' object
    // has no attribute '__lt__'` ✗（官方 `test__colorize` 末条 ✓）。
    // 守卫：`__delattr__` 自身不再递归 ✓；**`object` 的默认实现**不在这里调（它就是"删实例字典"，即本函数下文 ✓）。
    if !skip_user_hook && name != "__delattr__" {
        // SAFETY: object 是存活对象。
        let object_type = unsafe { object.as_ref() }.ty();
        let object_default = instance.hot_type(HotId::Object);
        if let Some((owner, hook)) = instance.type_lookup_owner(object_type, "__delattr__") {
            let is_object_default = object_default.is_some_and(|default| default == owner);
            if !is_object_default {
                let name_object = instance.new_str(name);
                let returned = call_callable(
                    instance,
                    hook,
                    Some(object),
                    vec![name_object],
                    Vec::new(),
                    0,
                );
                // 形参所有权（round 98 起默认）：帧已归还实参 ⇒ 不再补这一份（`PYAWA_FRAME_OWN=0` 才补）。
                if !crate::instance::frame_own_params() {
                    instance.release(name_object);
                }
                release(instance, returned?);
                return Ok(());
            }
        }
    }
    // **数据描述符 `__delete__`** ✓（第 192 轮）：类型 MRO 上若有 `__delete__` ⇒ 调它 ✓（优先于实例字典 ✓）。
    {
        // SAFETY: object 是存活对象。
        let object_type = unsafe { object.as_ref() }.ty();
        if let Some(found) = instance.type_lookup(object_type, name) {
            // SAFETY: found 由类型字典持有。
            let found_ty = unsafe { found.as_ref() }.ty();
            if let Some(deleter) = instance.type_lookup(found_ty, "__delete__") {
                let this = instance.retain(object);
                let returned = call_callable(
                    instance,
                    deleter,
                    Some(found),
                    vec![this],
                    Vec::new(),
                    0,
                )?;
                release(instance, returned);
                return Ok(());
            }
        }
    }
    // **类型属性的删除**（task-13 #d）：参照里 `del C.__name__` 一律 TypeError ——
    // heap type（用户类）⇒ `cannot delete '<name>' attribute of immutable type '<名>'`；
    // 静态类型（含 `type` 自己）⇒ `cannot set '<name>' attribute of immutable type '<名>'`（实测原话是 set）。
    if instance.is_type_object(object) && matches!(name, "__name__" | "__qualname__" | "__module__") {
        let current = instance.type_name_value(object);
        let target_type = object.cast::<crate::TypeObject>();
        if instance.is_user_type_object(target_type) {
            return Err(raise_builtin(
                instance,
                "TypeError",
                &format!("cannot delete '{name}' attribute of immutable type '{current}'"),
            ));
        }
        return Err(raise_builtin(
            instance,
            "TypeError",
            &format!("cannot set '{name}' attribute of immutable type '{current}'"),
        ));
    }
    let mapping = instance_attributes(instance, object).ok_or_else(missing)?;
    // **哈希索引删**（round 250 性能，A2-5）：不再线性扫 ✓。
    let (key, value) = instance.dict_remove_by_name(mapping, name).ok_or_else(missing)?;
    release(instance, key);
    release(instance, value);
    Ok(())
}

/// **`in` 的公开入口**（`operator.contains` 用；与字节码 `CONTAINS_OP` 共用同一份实现）。
///
/// 参数顺序照参照：`contains(容器, 项)`。
pub fn contains_public(
    instance: &Instance,
    container: NonNull<Header>,
    item: NonNull<Header>,
    opcode: u8,
) -> Result<bool, ExecError> {
    contains(instance, container, item, opcode)
}

/// `+=` 的**就地**语义（`NB_INPLACE_ADD`）：`list` 是**就地 extend**（别名可见，实测），
/// 其余类型退化为基运算 `+`（不可变 ⇒ 重新绑定与就地不可区分）。
/// **就地运算的用户 dunder 派发**（round 109，PEP 203 口径）：`x op= y` 先看
/// `type(x)` 的 MRO 上有没有 `__iop__`（**不含 `object` 默认**——它本来就不定义这些）；
/// 有就调：返回 `NotImplemented` ⇒ 落回"基运算 + 重新绑定" ✓；没有 ⇒ `None`（调用方走快路）✓。
fn inplace_dunder(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
    dunder: &str,
) -> Result<Option<NonNull<Header>>, ExecError> {
    // **宿主对象**：类型 MRO 没有 `__iadd__` 等条目，但 `getattr_fn` 可能就是唯一实现。
    if !(instance.has_host_object_ops(left)
        || resolve_dunder(instance, left, dunder).overrides(instance))
    {
        return Ok(None);
    }
    // 容器快路（list／set／dict）没在类型字典里登记这些 dunder ⇒ 到这里只会是**用户覆写** ✓。
    let Some(result) = call_protocol_method(instance, left, dunder, &[right])? else {
        return Ok(None);
    };
    if result == instance.not_implemented() {
        // SAFETY: result 是新引用。
        unsafe { instance.release_object(result.as_ptr()) };
        return Ok(None);
    }
    Ok(Some(result))
}

/// 符号 ⇒ 就地 dunder 名（`None` ⇒ 该符号没有就地协议 ✓）。
fn inplace_dunder_name(symbol: &str) -> Option<&'static str> {
    Some(match symbol {
        "+" => "__iadd__",
        "-" => "__isub__",
        "*" => "__imul__",
        "/" => "__itruediv__",
        "//" => "__ifloordiv__",
        "%" => "__imod__",
        "**" => "__ipow__",
        "<<" => "__ilshift__",
        ">>" => "__irshift__",
        "&" => "__iand__",
        "|" => "__ior__",
        "^" => "__ixor__",
        "@" => "__imatmul__",
        _ => return None,
    })
}

pub(crate) fn inplace_add(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    // **list 的 `+=` 特殊口径**（round 114，照参照实测）：左侧是 **list 族且 `__iadd__` 的落地类型是
    // 内建 `list`**（用户没覆写）时——右侧是 list／tuple ⇒ 就地扩展 ✓；**否则回退 `+` 的反射协议** ✓
    // （`l = list('spam'); l += UserList('eggs')` ⇒ 结果类型 **UserList** ✓、`l += 'eggs'` ⇒ TypeError ✓；
    // 先前统一先调 `list.__iadd__`（收任意可迭代）⇒ 就地扩展、类型仍是 list ✗）。
    let left_ty = unsafe { left.as_ref() }.ty();
    let list_ty = instance.hot_type(HotId::List);
    let builtin_list_iadd = list_ty.is_some_and(|list_ty| {
        instance.is_subtype(left_ty, list_ty)
            && match instance.type_lookup_owner(left_ty, "__iadd__") {
                // `list` 的 `__iadd__` **不在类型字典里**（走本层的 dunder 分派表）⇒ `None` 也是内建口径 ✓；
                // 用户子类显式覆写 ⇒ owner 是子类 ⇒ 走通用 dunder 派发 ✓。
                Some((owner, _)) => owner == list_ty,
                None => true,
            }
    });
    if builtin_list_iadd {
        let right_ty = unsafe { right.as_ref() }.ty();
        let is_list = list_ty.is_some_and(|list_ty| instance.is_subtype(right_ty, list_ty));
        let is_tuple = instance.hot_type(HotId::Tuple)
            .is_some_and(|tuple_ty| instance.is_subtype(right_ty, tuple_ty));
        // **右侧自带用户 `__radd__` ⇒ 走 `+` 的反射协议**（参照实测：`list += UserList("x")`／
        // `list += R()`（R 有 `__radd__`）⇒ **反射结果胜出**；没有 `__radd__` 的可迭代 ⇒ 就地扩展 ✓）。
        let user_radd = instance
            .type_lookup_owner(right_ty, "__radd__")
            .is_some_and(|(owner, _)| {
                !instance.hot_type_is_any(
                    owner,
                    &[
                        HotId::Int,
                        HotId::Bool,
                        HotId::Float,
                        HotId::Complex,
                        HotId::Str,
                        HotId::Bytes,
                        HotId::List,
                        HotId::Tuple,
                        HotId::Dict,
                    ],
                )
            });
        if !is_list && !is_tuple && user_radd {
            return concat_public(instance, left, right, opcode);
        }
    }
    // **用户 `__iadd__` 优先**（round 109）：`x += y` 先问 `type(x).__iadd__` ✓。
    if let Some(result) = inplace_dunder(instance, left, right, "__iadd__")? {
        return Ok(result);
    }
    if Some(unsafe { left.as_ref() }.ty()) == instance.hot_type(HotId::List) {
        let items = sequence_items(instance, right, opcode)?;
        // SAFETY: 类型身份已确认，且 left 是帧值栈上的存活对象。
        let list = unsafe { &*left.as_ptr().cast::<ListObject>() };
        for item in items {
            list.append(item);
        }
        // SAFETY: 就地改动后返回**同一个对象**（新引用），调用方随后 `STORE` 回去
        unsafe { instance.incref_object(left.as_ptr()) };
        return Ok(left);
    }
    // 非 `list`：走 `+` 的**公开入口** `concat_public`（`str`／`bytes`／`tuple` 的拼接在那儿，
    // 其余落 `arithmetic_public`）——第一版这里写的是 `arithmetic_public`，被语料 `s += 'b'` 打回
    concat_public(instance, left, right, opcode)
}

/// **`set` 的就地位运算**（`|=`／`&=`／`-=`／`^=`）：在 `left`（`set` 族、**可变**）上就地改，
/// 返回**同一对象的新引用** ✓（`s is s_old` 为真 ✓，参照实测 ✓）。
///
/// 右侧只认 `set`／`frozenset`（含子类）——参照实测 `s |= [4]` 报
/// `TypeError: unsupported operand type(s) for |=: 'set' and 'list'` ✓，
/// **不是** `set.update` 那条"任意可迭代"的路 ✗（别把两处混成一件事）。
fn inplace_set_operation(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
    symbol: &str,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    // SAFETY: 调用方刚核过 left 是 `set` 族 ⇒ 载荷就是 `SetObject` ✓。
    let left_set = unsafe { &*left.as_ptr().cast::<crate::builtin_objects::SetObject>() };
    // 借用视图（**不**持有引用 ✓）。右侧不是集合族 ⇒ 报同位运算的 `TypeError`（**符号带 `=`** ✓，
    // 参照 `set |= list` 的消息里就是 `|=` ✓）。
    let Some(right_items) = instance.set_items(right) else {
        return Err(unsupported_operand(instance, left, right, &format!("{symbol}=")));
    };
    if symbol == "|" {
        // **并集**＝就地 `update` ✓：右侧里左侧没有的元素搬进来。`set_items` 给的是**借用** ✓
        // ⇒ 每项先 `retain` 再交给 `SetObject` 持有 ✓（`OM-16`）。
        for item in right_items {
            let known = left_set
                .position_of_checked(|candidate| values_equal_public(instance, candidate, item))?
                .is_some();
            if !known {
                instance.retain(item);
                left_set.insert_raw(item);
            }
        }
    } else {
        // **交／差／对称差**：先按**基运算**算出新集合（**一处真相**：`set_operation` ✓，
        // 它照参照给一个**自有引用**的新 `set` ✓），再把 `left` 的内容**整体换掉** ✓ ——
        // 这样 `&= s`／`^= s` 这类自身别名也安全（两边都读完之后才动 `left` ✓）。
        let fresh = set_operation(instance, left, right, symbol)?;
        let fresh_items = instance.set_items(fresh).expect("刚由 set_operation 造出的 set");
        // 清空 `left`：每个元素那份引用由本对象持有 ⇒ 归还引擎 ✓（照 `OM-20` 的纪律）。
        while let Some(removed) = left_set.remove(0) {
            // SAFETY: removed 由 left 持有。
            unsafe { instance.release_object(removed.as_ptr()) };
        }
        for item in fresh_items {
            // fresh 持有的那些引用还在 ⇒ 这里再 `retain` 一份交给 left ✓。
            instance.retain(item);
            left_set.insert_raw(item);
        }
        // fresh 自己那份（连同它持有的元素引用）归还 ✓。
        // SAFETY: fresh 是 `set_operation` 刚给的新引用。
        unsafe { instance.release_object(fresh.as_ptr()) };
    }
    let _ = opcode;
    // 就地改完 ⇒ 回**同一个对象**的新引用（调用方随后 `STORE` 回去 ✓；`OM-16`）。
    Ok(instance.retain(left))
}

/// 往 `mapping` 写入一对**自有引用**（`key`／`value` 各一份由本函数接管 ✓）。
///
/// 已有键 ⇒ 只替换值（旧值归还引擎 ✓）、手上那份 `key` 也归还 ✓；新键 ⇒ `insert_raw` 接管两份 ✓。
/// 照 `dict.update`（`crate::builtin::dict::dict_update_native`）的同一套引用账。
fn dict_put_owned(
    instance: &Instance,
    mapping: NonNull<Header>,
    key: NonNull<Header>,
    value: NonNull<Header>,
) -> Result<(), ExecError> {
    // SAFETY: 调用方保证 mapping 是本实例的 dict。
    let object = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
    match crate::builtin::dict::dict_position(instance, mapping, key)? {
        Some(index) => {
            if let Some(old) = object.set_value_at(index, value) {
                // SAFETY: 旧值那份引用由本对象持有 ⇒ 归还引擎 ✓。
                unsafe { instance.release_object(old.as_ptr()) };
            }
            // 键已在字典里（不替换键）⇒ 我们手上这份 key 归还引擎 ✓。
            // SAFETY: key 由调用方转交。
            unsafe { instance.release_object(key.as_ptr()) };
        }
        None => object.insert_raw(key, value),
    }
    Ok(())
}

