//! **`subscript` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `subscript_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：`builtin_type`、`exception_type`、`index_payload`、`is_type_object`、`new_exception_with_args`、`normalize_index`、`push`、`raise`、`raise_builtin`、`release`、`sequence_items`、`slice_bounds`、`slice_positions`、`values_equal` ✓；
//! * `use` 块照抄原文件 ✓（`cargo fix` 随后删多余的 ✓），缺失项由自愈循环补 ✓。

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

/// 按路线执行下标**写**（`value` 的接管契约：无论成败都归这个函数处理）。
fn dispatch_set(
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
