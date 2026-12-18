use crate::HotId;
use crate::executor::{new_exception_with_args, normalize_index, raise, raise_builtin, release, scalar_index, sequence_items, slice_bounds, slice_positions};
use crate::builtin_objects::{BytearrayObject, BytesObject};
use crate::builtin_objects::DictObject;
use crate::executor::ExecError;
use crate::header::Header;
use crate::instance::Instance;
use crate::builtin_objects::ListObject;
use core::ptr::NonNull;
use crate::builtin_objects::TupleObject;


/// 键是 `slice` 时的下标读：`bytes`／`list`／`tuple`／`str` 四族共用边界规则。
pub(crate) fn subscript_slice(
    instance: &Instance,
    container: NonNull<Header>,
    key: NonNull<Header>,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    // SAFETY: container 是存活对象。
    let container_type = unsafe { container.as_ref() }.ty();
    // **`bytes`／`bytearray`（含子类）**（round 102）：先前 `bytes_value` 只认精确 `bytes` ✗
    // ⇒ 子类切片得到**空** bytes ✗（`test_xml_etree` 的 `BadElementPath` 是 str 子类，同类问题 ✓）。
    if instance.is_subtype(container_type, instance.hot_type(HotId::Bytes).expect("bytes 已登记"))
        || instance.is_subtype(container_type, instance.hot_type(HotId::ByteArray).expect("bytearray 已登记"))
    {
        let value = instance.bytes_like_value(container).unwrap_or_default();
        let (start, stop, step) = slice_bounds(instance, key, value.len())?;
        let picked: Vec<u8> = slice_positions(start, stop, step)
            .into_iter()
            .map(|position| value[position])
            .collect();
        return Ok(instance.new_bytes(&picked));
    }
    if instance.is_subtype(container_type, instance.hot_type(HotId::List).expect("list 已登记")) {
        // SAFETY: 类型身份已确认。
        let object = unsafe { &*container.as_ptr().cast::<ListObject>() };
        let (start, stop, step) = slice_bounds(instance, key, object.len())?;
        let mut items: Vec<NonNull<Header>> = Vec::new();
        for position in slice_positions(start, stop, step) {
            if let Some(item) = object.item(position) {
                // SAFETY: 值由列表持有，存活；新列表要自己那份。
                unsafe { instance.incref_object(item.as_ptr()) };
                items.push(item);
            }
        }
        return Ok(instance.new_list(items));
    }
    if instance.is_subtype(container_type, instance.hot_type(HotId::Tuple).expect("tuple 已登记")) {
        // SAFETY: 同上。
        let object = unsafe { &*container.as_ptr().cast::<TupleObject>() };
        let (start, stop, step) = slice_bounds(instance, key, object.len())?;
        let mut items: Vec<NonNull<Header>> = Vec::new();
        for position in slice_positions(start, stop, step) {
            if let Some(item) = object.item(position) {
                // SAFETY: 同上。
                unsafe { instance.incref_object(item.as_ptr()) };
                items.push(item);
            }
        }
        return Ok(instance.new_tuple(items));
    }
    if instance.is_str_object(container) {
        // P3-38 S2a-2 批 2：`str` 按**码点**切（孤立代理各占一格 ✓；不再是 UTF-8 字节层）。
        // **子类沿用 str 布局** ✓（round 102）：含 `BadElementPath` 这类 str 子类 ✓。
        let points = instance
            .str_code_point_vec(container)
            .expect("类型刚确认是 str（含子类）");
        let (start, stop, step) = slice_bounds(instance, key, points.len())?;
        let picked: Vec<u32> = slice_positions(start, stop, step)
            .into_iter()
            .map(|position| points[position])
            .collect();
        return Ok(instance.new_str_code_points(&picked));
    }
    // **`__getitem__` 协议** ✓（第 626 轮）：参照里 `obj[i:j]` 一律把 **slice 对象**交给**类型上**的
    // `__getitem__` ✓（特殊方法走类型 ✓）⇒ 任何实现了 `__getitem__` 的类型／用户类都能切 ✓。
    // 先前只接内建四种 ✗ ⇒ `Lib/re/_parser.py` 的 `SubPattern`（`def __getitem__` ✓）一被切就报
    // "切片只接线了 bytes／list／tuple／str" ✗（本轮实测 ✓）。
    match crate::executor::attribute_lookup(instance, container, "__getitem__") {
        Ok(crate::executor::Attribute::Method { function, this }) => {
            // 实参按**按值**交出去 ⇒ 给 key 添一份新引用 ✓。
            // SAFETY: key 是帧值栈上的存活对象。
            unsafe { instance.incref_object(key.as_ptr()) };
            return crate::executor::call::call_callable(
                instance,
                function,
                Some(this),
                vec![key],
                Vec::new(),
                opcode,
            );
        }
        Ok(crate::executor::Attribute::Value(method)) | Ok(crate::executor::Attribute::Owned(method)) => {
            // SAFETY: 同上。
            unsafe { instance.incref_object(key.as_ptr()) };
            return crate::executor::call::call_callable(
                instance,
                method,
                Some(container),
                vec![key],
                Vec::new(),
                opcode,
            );
        }
        // `Attribute` 只有三个变体 ⇒ 上面两个 `Ok` 臂已覆盖全部 `Ok` ✓（写 `Ok(_)` 会触发
        // "unreachable pattern" 警告 ✗，而第 1 项闸门要求 0 警告 ✓）。
        Err(error) => {
            // **探针丢异常要还引用**（round 198 真泄漏修 ✗）。
            crate::executor::runtime::discard_error(instance, &error);
        }
    }
    // **报错里带上类型名** ✓（第 626 轮 ✓）：没有它只能看到"尚未接线" ✗，定位要绕远路 ✓。
    Err(ExecError::Unsupported {
        opcode,
        what: Box::leak(
            format!(
                "切片只接线了 bytes／list／tuple／str／`__getitem__`；这里是 '{}'",
                instance.type_name(instance.type_of(container))
            )
            .into_boxed_str(),
        ),
    })
}

/// 下标**读**（`BINARY_OP` ＋ `NB_SUBSCR`，3.14 无 `BINARY_SUBSCR`）。返回**新引用**。

/// **用户覆写的下标协议**（round 114）：`type` 的 MRO 上 `__getitem__`／`__setitem__`／`__delitem__`
/// 的落地类型**不是**内建容器（`list`／`tuple`／`dict`／`str`／`bytes`／`bytearray`）⇒ 必须先派发用户方法 ✓
/// （参照：`class D(dict): def __getitem__…` 的 `d[k]` 走 Python 方法 ✓；`test_descrtut` 的
/// `a[0]`／`a['noway']` 期望返回 `self.default` 就靠这条 ✓）。
fn user_overrides_subscript(instance: &Instance, ty: NonNull<crate::TypeObject>, name: &str) -> bool {
    let Some((owner, _)) = instance.type_lookup_owner(ty, name) else {
        return false;
    };
    !instance.hot_type_is_any(
        owner,
        &[HotId::List, HotId::Tuple, HotId::Dict, HotId::Str, HotId::Bytes, HotId::ByteArray],
    )
}

/// **阶段 0 形状 IC**：下标的分派**路线**（只记"走哪条路"，不记键／值／位置）。
///
/// 特殊方法一律从**类型**上找 ⇒ 路线只取决于容器类型。缓存的守卫就是
/// 「容器类型指针 ＋ `Instance::type_version()`」：类字典一变，版本前进，条目作废。
///
/// `0` 留给"未缓存"，其余从 1 起数。读／写共用一套取值，写路径只会产出它那几档。
#[derive(Clone, Copy, PartialEq, Eq)]
enum SubscriptRoute {
    /// 类型覆盖了下标协议 ⇒ 先给用户方法。
    User = 1,
    Tuple = 2,
    List = 3,
    Deque = 4,
    Dict = 5,
    /// 容器**自己**是类型对象 ⇒ `list[int]` 的 `GenericAlias`（只有读有这一档）。
    TypeAlias = 6,
    Str = 7,
    Bytes = 8,
    /// 类型自带 `__getitem__`（`type_lookup` 命中，且不是内建容器）⇒ 直接调。
    TypeDunder = 9,
    /// 只剩属性通道（`attribute_lookup`）；找不到就是"未接线"（写的尾巴也在这里）。
    Attribute = 10,
}

impl SubscriptRoute {
    fn code(self) -> usize {
        self as usize
    }

    fn from_code(code: usize) -> Option<Self> {
        let route = match code {
            1 => Self::User,
            2 => Self::Tuple,
            3 => Self::List,
            4 => Self::Deque,
            5 => Self::Dict,
            6 => Self::TypeAlias,
            7 => Self::Str,
            8 => Self::Bytes,
            9 => Self::TypeDunder,
            10 => Self::Attribute,
            _ => return None,
        };
        Some(route)
    }
}

/// 形状表里"下标读路线"的 `kind`（见 [`crate::frame::ShapeCacheEntry`] 的分用表）。
///
/// **编号避开 1–4**：1／2 是属性读写、3 是 `LOAD_GLOBAL` 的全局位置；4／5 在另一张
/// （`CodeObject` 的 `AttrInline`）表里。同一张帧级表按偏移分槽，编号撞了不会跑错指令，
/// 但读代码的人会以为有别的含义。
const KIND_SUBSCRIPT_GET: u8 = 6;
/// 形状表里"下标写路线"的 `kind`。
const KIND_SUBSCRIPT_SET: u8 = 7;

/// 下标**读**的路线判定（**一处真相**）：慢路径与形状 IC 都走这一条。
///
/// 判定次序照抄原来的内建阶梯 —— 次序本身有语义（`dict` 子类若覆写了 `__getitem__`
/// 就不能吃哈希快路）。这里**不看键**：键是不是 `slice` 由调用方先分流。
fn resolve_get_route(
    instance: &Instance,
    container: NonNull<Header>,
    container_type: NonNull<crate::TypeObject>,
) -> SubscriptRoute {
    if instance.is_subtype(container_type, instance.hot_type(HotId::Tuple).expect("tuple 已登记")) {
        return SubscriptRoute::Tuple;
    }
    if instance.is_subtype(container_type, instance.hot_type(HotId::List).expect("list 已登记")) {
        return SubscriptRoute::List;
    }
    // **`deque` 的下标读**（round 203）：参照 `collections.deque` 支持 `d[i]`（负下标归一 ✓）。
    if instance.is_subtype(container_type, instance.hot_type(HotId::Deque).expect("deque 已登记")) {
        return SubscriptRoute::Deque;
    }
    // **`dict` 子类覆写 `__getitem__` 时走协议**（round 212 真 bug 修 ✗）：
    // `class lowerdict(dict): def __getitem__(self,k): …`（`test_collections.TestChainMap.test_new_child`）
    // 先前无条件走"哈希查键"快路 ⇒ `mapping['B']` 跳过覆写 ✗（ChainMap 的 `__getitem__` 靠它 ✓）。
    let dict_type = instance.hot_type(HotId::Dict).expect("dict 已登记");
    if instance.is_subtype(container_type, dict_type)
        && instance.type_lookup(container_type, "__getitem__")
            == instance.type_lookup(dict_type, "__getitem__")
    {
        return SubscriptRoute::Dict;
    }
    // **类型下标** ✓（第 214 轮）：`list[int]` ✓ —— `Lib/types.py` 要 `type(list[int])` ✓。
    if instance.is_type_object(container) {
        return SubscriptRoute::TypeAlias;
    }
    // **`str` 子类也走这条**（round 136）：`test_re` 的 `class my_unicode(str)` 实例取下标
    // （`re.compile(my_unicode("abc"))` 内部）先前落到「下标只接线了 …」✗ ⇒ 现在按子类判 ✓。
    if instance.is_subtype(container_type, instance.singletons().str_type()) {
        return SubscriptRoute::Str;
    }
    // `bytes`：整数下标给**整数**（`b'abc'[0] == 97`，实测）。
    if instance.is_subtype(container_type, instance.hot_type(HotId::Bytes).expect("bytes 已登记")) {
        return SubscriptRoute::Bytes;
    }
    // **协议回退**（第 514 轮真 bug 修 ✗）：类型自带 `__getitem__` ⇒ 调它 ✓
    //（`os.environ['X']` 的 `_Environ` 正是这条 ✓；`range` 的整数下标也走这里 ✓）。
    if instance.type_lookup(container_type, "__getitem__").is_some() {
        return SubscriptRoute::TypeDunder;
    }
    SubscriptRoute::Attribute
}

/// `obj[key]` 的**公开入口**（`BINARY_SUBSCR`）：先派发用户覆写 `__getitem__`，再进内建快路 ✓。
pub(crate) fn subscript_get(
    instance: &Instance,
    container: NonNull<Header>,
    key: NonNull<Header>,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    let container_type = unsafe { container.as_ref() }.ty();
    // **用户覆写 `__getitem__` 优先**（round 114，含切片键 ✓）。
    if user_overrides_subscript(instance, container_type, "__getitem__") {
        if let Some(result) = crate::executor::call::call_object_method(
            instance,
            container,
            "__getitem__",
            &[key],
        )? {
            return Ok(result);
        }
    }
    subscript_get_inner(instance, container, key, opcode)
}

/// **内建下标读**（不派发用户 `__getitem__`）：`dict.__getitem__`／`list.__getitem__` 等**原生**
/// 实现走这里 ✓ —— 否则"用户 `__getitem__` 里调 `dict.__getitem__`"会无限递归 ✗（round 114 实测）。
pub(crate) fn subscript_get_inner(
    instance: &Instance,
    container: NonNull<Header>,
    key: NonNull<Header>,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    // SAFETY: container 与 key 都是帧值栈上的存活对象。
    let container_type = unsafe { container.as_ref() }.ty();
    let route = resolve_get_route(instance, container, container_type);
    dispatch_get(instance, route, container, container_type, key, opcode)
}

/// 按路线执行下标**读**（内建快速路径的本体）。
///
/// 每条臂都是原来阶梯里的一档，只是"要不要进这一档"已经在 [`resolve_get_route`] 定过了。
fn dispatch_get(
    instance: &Instance,
    route: SubscriptRoute,
    container: NonNull<Header>,
    container_type: NonNull<crate::TypeObject>,
    key: NonNull<Header>,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    // **切片**（`P1-12`）：键是 `slice` 时走切片路径（四个序列类型共用一套边界规则）
    if Some(unsafe { key.as_ref() }.ty()) == instance.hot_type(HotId::Slice) {
        return subscript_slice(instance, container, key, opcode);
    }
    match route {
        SubscriptRoute::Tuple => {
            // SAFETY: 类型身份已确认。
            let object = unsafe { &*container.as_ptr().cast::<TupleObject>() };
            let index = scalar_index(instance, key, "tuple")?;
            let position = match normalize_index(index, object.len()) {
                Some(position) => position,
                None => return Err(raise_builtin(instance, "IndexError", "tuple index out of range")),
            };
            let value = object.item(position).expect("已经检查过范围");
            // SAFETY: value 由容器持有，存活。
            unsafe { instance.incref_object(value.as_ptr()) };
            return Ok(value);
        }
        SubscriptRoute::List => {
            // SAFETY: 同上。
            let object = unsafe { &*container.as_ptr().cast::<ListObject>() };
            let index = scalar_index(instance, key, "list")?;
            let position = match normalize_index(index, object.len()) {
                Some(position) => position,
                None => return Err(raise_builtin(instance, "IndexError", "list index out of range")),
            };
            let value = object.item(position).expect("已经检查过范围");
            // SAFETY: 同上。
            unsafe { instance.incref_object(value.as_ptr()) };
            return Ok(value);
        }
        // **`deque` 的下标读**（round 203）：参照 `collections.deque` 支持 `d[i]`（负下标照旧归一 ✓）。
        SubscriptRoute::Deque => {
            // SAFETY: 类型身份已确认。
            let object = unsafe { &*container.as_ptr().cast::<crate::builtin_objects::DequeObject>() };
            let index = scalar_index(instance, key, "deque")?;
            let position = match normalize_index(index, object.len()) {
                Some(position) => position,
                None => return Err(raise_builtin(instance, "IndexError", "deque index out of range")),
            };
            let value = object.item(position).expect("刚刚检查过范围");
            // SAFETY: value 由容器持有，存活。
            unsafe { instance.incref_object(value.as_ptr()) };
            return Ok(value);
        }
        // **`dict` 子类覆写 `__getitem__` 时走协议**（round 212 真 bug 修 ✗）：
        // `class lowerdict(dict): def __getitem__(self,k): …`（`test_collections.TestChainMap.test_new_child`）
        // 先前无条件走"哈希查键"快路 ⇒ `mapping['B']` 跳过覆写 ✗（ChainMap 的 `__getitem__` 靠它 ✓）。
        SubscriptRoute::Dict => {
            // 不可哈希的键 ⇒ 参照的 `TypeError` ✓（task-46；本层 dict 不哈希 ⇒ 必须显式拦 ✗）。
            crate::builtin::dict::reject_unhashable_key(instance, key)?;
            // SAFETY: 同上。
            let object = unsafe { &*container.as_ptr().cast::<DictObject>() };
            // `KeyError` 的 `args` 就是那个键（实测：`KeyError('nope')`），不是一条消息。
            // **按哈希索引查**（`P3-41` round 42）：先前每次线性扫 ⇒ 大表 O(n²)。
            let position = match instance.dict_lookup_key_checked(container, key)? {
                Some(position) => position,
                None => {
                    // **`__missing__` 派发**（round 116）：`dict` 子类定义了 `__missing__` ⇒
                    // 缺键时调它 ✓（参照语义 ✓；`test_dict.test_missing` 的 `D[2] ⇒ 42` ✓）。
                    let has_missing = instance
                        .type_lookup_owner(container_type, "__missing__")
                        .is_some_and(|(owner, _)| Some(owner) != instance.hot_type(HotId::Dict));
                    if has_missing {
                        if let Some(found) =
                            crate::executor::call::call_object_method(instance, container, "__missing__", &[key])?
                        {
                            return Ok(found);
                        }
                    }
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
            let (_, value) = object.entry(position).expect("刚查到的位置");
            // SAFETY: 同上。
            unsafe { instance.incref_object(value.as_ptr()) };
            return Ok(value);
        }
        // **类型下标** ✓（第 214 轮）：`list[int]` ✓ —— `Lib/types.py` 要 `type(list[int])` ✓（`GenericAlias` ✓）。
        SubscriptRoute::TypeAlias => {
            // **借用** ✓：`key` 是帧值栈上的存活对象 ✓，`new_generic_alias` 记账 ✓。
            return Ok(instance.new_generic_alias(container, key));
        }
        // **`str` 子类也走这条**（round 136）：`test_re` 的 `class my_unicode(str)` 实例取下标
        // （`re.compile(my_unicode("abc"))` 内部）先前落到「下标只接线了 …」✗ ⇒ 现在按子类判 ✓。
        SubscriptRoute::Str => {
            // P3-38 S2a-2 批 2：整数下标按**码点**取（负下标照旧归一 ✓；孤立代理也占一格 ✓）。
            let points = instance
                .str_code_point_vec(container)
                .expect("类型刚确认是 str");
            let index = scalar_index(instance, key, "string")?;
            let position = match normalize_index(index, points.len()) {
                Some(position) => position,
                None => {
                    return Err(raise_builtin(instance, "IndexError", "string index out of range"))
                }
            };
            return Ok(instance.new_str_code_point(points[position]));
        }
        // `bytes`：整数下标给**整数**（`b'abc'[0] == 97`，实测）；切片随 `slice` 类型（M3+）再接线
        SubscriptRoute::Bytes => {
            // SAFETY: 类型身份已确认。
            let value = unsafe { &*container.as_ptr().cast::<BytesObject>() }.value().to_vec();
            let index = scalar_index(instance, key, "byte")?;
            let position = match normalize_index(index, value.len()) {
                Some(position) => position,
                None => return Err(raise_builtin(instance, "IndexError", "index out of range")),
            };
            return Ok(instance.new_int(i64::from(value[position])));
        }
        // **协议回退**（第 514 轮真 bug 修 ✗）：类型自带 `__getitem__` ⇒ 调它 ✓
        // （`os.environ['X']` 的 `_Environ` 正是这条 ✓；与 `iter.rs` 的 `__contains__` 回退同一口径 ✓）。
        SubscriptRoute::TypeDunder => {
            let found = instance
                .type_lookup(container_type, "__getitem__")
                .expect("路线判定刚确认类型上有 __getitem__");
            instance.retain(key);
            return crate::executor::call::call_callable(
                instance,
                found,
                Some(container),
                vec![key],
                Vec::new(),
                opcode,
            );
        }
        // **`__getitem__` 协议回退** ✓（第 627 轮）：内建那几种之外，属性通道里找到 `__getitem__` 就交给它 ✓
        //（`range` 的整数下标正走这里 ✓ —— 先前只有切片那一支接了协议 ✗ ⇒ 报"下标只接线了 …" ✓）。
        SubscriptRoute::Attribute => {
        match crate::executor::attribute_lookup(instance, container, "__getitem__") {
            Ok(crate::executor::Attribute::Method { function, this }) => {
                // SAFETY: key 是帧值栈上的存活对象，按值交出去要添一份新引用 ✓。
                unsafe { instance.incref_object(key.as_ptr()) };
                return crate::executor::call::call_callable(
                    instance,
                    function,
                    Some(this),
                    vec![key],
                    Vec::new(),
                    opcode,
                );
            }
            Ok(crate::executor::Attribute::Value(method))
            | Ok(crate::executor::Attribute::Owned(method)) => {
                // SAFETY: 同上。
                unsafe { instance.incref_object(key.as_ptr()) };
                return crate::executor::call::call_callable(
                    instance,
                    method,
                    Some(container),
                    vec![key],
                    Vec::new(),
                    opcode,
                );
            }
            Err(error) => {
                // **探针丢异常要还引用**（round 198 真泄漏修 ✗）。
                crate::executor::runtime::discard_error(instance, &error);
            }
        }
        Err(ExecError::Unsupported {
            opcode,
            what: Box::leak(
                format!(
                    "下标只接线了 tuple／list／dict／str／bytes（含 `__getitem__` 协议回退）；这里是 '{}'",
                    instance.type_name(instance.type_of(container))
                )
                .into_boxed_str(),
            ),
        })
        }
        // **用户覆写 `__getitem__`**（round 114，含切片键 ✓）：先给用户方法；它没接住
        // （`call_object_method` 返回 `None`）就按内建路线继续 —— 与 [`subscript_get`] 同口径。
        SubscriptRoute::User => {
            if let Some(result) =
                crate::executor::call::call_object_method(instance, container, "__getitem__", &[key])?
            {
                return Ok(result);
            }
            let rest = resolve_get_route(instance, container, container_type);
            dispatch_get(instance, rest, container, container_type, key, opcode)
        }
    }
}

/// **阶段 0 形状 IC**：解释器 `BINARY_OP` ＋ `NB_SUBSCR` 的入口。
///
/// 命中（容器类型 ＋ 类型版本都对得上）就跳过整条 `is_subtype`／`type_lookup` 判定链；
/// 未命中走一次判定并写回形状表。语义与 [`subscript_get`] 完全一致 —— 只是"哪条路"被记住了。
pub(crate) fn subscript_get_cached(
    instance: &Instance,
    frame: &crate::Frame,
    container: NonNull<Header>,
    key: NonNull<Header>,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    // SAFETY: container 是帧值栈上的存活对象。
    let container_type = unsafe { container.as_ref() }.ty();
    let offset = frame.instruction_pointer();
    let route = recall_route(instance, frame, offset, container_type, KIND_SUBSCRIPT_GET).unwrap_or_else(|| {
        let route = if user_overrides_subscript(instance, container_type, "__getitem__") {
            SubscriptRoute::User
        } else {
            resolve_get_route(instance, container, container_type)
        };
        remember_route(instance, frame, offset, container_type, KIND_SUBSCRIPT_GET, route);
        route
    });
    dispatch_get(instance, route, container, container_type, key, opcode)
}

/// 取缓存的路线：`None` ＝ 未命中（这个偏移没缓存过、容器类型变了，或类型版本前进了）。
fn recall_route(
    instance: &Instance,
    frame: &crate::Frame,
    offset: usize,
    container_type: NonNull<crate::TypeObject>,
    kind: u8,
) -> Option<SubscriptRoute> {
    let entry = frame.shape_cache_entry(offset);
    if entry.kind != kind
        || entry.type_address != container_type.as_ptr() as usize
        || entry.type_version != instance.type_version()
    {
        return None;
    }
    SubscriptRoute::from_code(entry.position)
}

/// 写回路线（只写"哪条路"；键／值／位置一概不记 ⇒ 命中后仍走原来的语义实现）。
fn remember_route(
    instance: &Instance,
    frame: &crate::Frame,
    offset: usize,
    container_type: NonNull<crate::TypeObject>,
    kind: u8,
    route: SubscriptRoute,
) {
    frame.set_shape_cache_entry(
        offset,
        crate::frame::ShapeCacheEntry {
            kind,
            type_address: container_type.as_ptr() as usize,
            type_version: instance.type_version(),
            position: route.code(),
            ..Default::default()
        },
    );
}

/// 下标**写**（`STORE_SUBSCR`；`value` 是**新引用**，无论成败都会被接手）。
pub(crate) fn subscript_set(
    instance: &Instance,
    container: NonNull<Header>,
    key: NonNull<Header>,
    value: NonNull<Header>,
    opcode: u8,
) -> Result<(), ExecError> {
    let container_type = unsafe { container.as_ref() }.ty();
    // **用户覆写 `__setitem__` 优先**（round 114）：`value` 那份由本函数接手 ⇒ 调用前后都要归还 ✓。
    if user_overrides_subscript(instance, container_type, "__setitem__") {
        return dispatch_set(
            instance,
            SubscriptRoute::User,
            container,
            container_type,
            key,
            value,
            opcode,
        );
    }
    subscript_set_inner(instance, container, key, value, opcode)
}

/// 下标**写**的路线判定（**一处真相**）：慢路径与形状 IC 都走这一条。
///
/// 与读不同，写只有 list／deque／dict 三条内建快路，其余一律交给 `__setitem__` 属性通道
/// —— 通道找不到时的"不可变类型"尾巴也归 `Attribute` 档（见 [`dispatch_set`]）。
fn resolve_set_route(
    instance: &Instance,
    container_type: NonNull<crate::TypeObject>,
) -> SubscriptRoute {
    if instance.is_subtype(container_type, instance.hot_type(HotId::List).expect("list 已登记")) {
        return SubscriptRoute::List;
    }
    // **`deque` 的下标写**（round 203）：参照 `d[i] = v`（负下标照旧归一 ✓；越界 `IndexError`）。
    if instance.is_subtype(container_type, instance.hot_type(HotId::Deque).expect("deque 已登记")) {
        return SubscriptRoute::Deque;
    }
    // **只有"用的就是 `dict` 自己那份 `__setitem__`"才走快路** ✓（第 702 轮 ✗ 修）：
    // `dict` 的**子类**若覆盖了 `__setitem__` ✓（上游 `enum._EnumDict` 就是 ✓）⇒ 必须交给它 ✓
    // —— 先前一律走内建快路 ✗ ⇒ 覆盖版的副作用被吞掉 ✓（实测 `nsdict.py` ✓）。
    let dict_type = instance.hot_type(HotId::Dict).expect("dict 已登记");
    if instance.is_subtype(container_type, dict_type)
        && instance.type_lookup(container_type, "__setitem__")
            == instance.type_lookup(dict_type, "__setitem__")
    {
        return SubscriptRoute::Dict;
    }
    SubscriptRoute::Attribute
}

