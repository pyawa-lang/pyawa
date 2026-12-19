// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **集合的四个运算符**（第 102 轮）：`&`（交）／`|`（并）／`-`（差）／`^`（对称差）⇒ **新 `set`** ✓。
///
/// 认元素用 `values_equal`（**值相等** ✓，与 `in` 同一口径 ✓）；`new_set` 接手所有权 ⇒ 每个元素
/// 都要先 `incref` 一份 ✓（`OM-16` ✓）。
pub(crate) fn set_operation(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
    symbol: &str,
) -> Result<NonNull<Header>, ExecError> {
    // SAFETY: 调用方刚核过两边都是 set 族，载荷就是 `SetObject` ✓。
    let left_set = unsafe { &*left.as_ptr().cast::<SetObject>() };
    // SAFETY: 同上。
    let right_set = unsafe { &*right.as_ptr().cast::<SetObject>() };
    let in_right = |value: NonNull<Header>| -> Result<bool, ExecError> {
        Ok(right_set
            .position_of_checked(|item| values_equal(instance, item, value))?
            .is_some())
    };
    let in_left = |value: NonNull<Header>| -> Result<bool, ExecError> {
        Ok(left_set
            .position_of_checked(|item| values_equal(instance, item, value))?
            .is_some())
    };
    let mut items: Vec<NonNull<Header>> = Vec::new();
    let push = |value: NonNull<Header>, items: &mut Vec<NonNull<Header>>| {
        // SAFETY: 值的存活由两侧集合保证；`new_set` 接手那一份。
        unsafe { instance.incref_object(value.as_ptr()) };
        items.push(value);
    };
    // **A-0**：比较可能报 `RecursionError` ⇒ 失败时把已 `incref` 的元素都还掉（别漏引用）。
    let build = (|| -> Result<(), ExecError> {
    match symbol {
        "|" => {
            for index in 0..left_set.len() {
                if let Some(item) = left_set.item(index) {
                    push(item, &mut items);
                }
            }
            for index in 0..right_set.len() {
                if let Some(item) = right_set.item(index) {
                    if !in_left(item)? {
                        push(item, &mut items);
                    }
                }
            }
        }
        "&" => {
            for index in 0..left_set.len() {
                if let Some(item) = left_set.item(index) {
                    if in_right(item)? {
                        push(item, &mut items);
                    }
                }
            }
        }
        "-" => {
            for index in 0..left_set.len() {
                if let Some(item) = left_set.item(index) {
                    if !in_right(item)? {
                        push(item, &mut items);
                    }
                }
            }
        }
        _ => {
            // `^`（对称差）
            for index in 0..left_set.len() {
                if let Some(item) = left_set.item(index) {
                    if !in_right(item)? {
                        push(item, &mut items);
                    }
                }
            }
            for index in 0..right_set.len() {
                if let Some(item) = right_set.item(index) {
                    if !in_left(item)? {
                        push(item, &mut items);
                    }
                }
            }
        }
    }
        Ok(())
    })();
    if let Err(error) = build {
        for value in items {
            // SAFETY: 上面每个元素各 `incref` 了一份。
            unsafe { instance.release_object(value.as_ptr()) };
        }
        return Err(error);
    }
    Ok(instance.new_set(items))
}

/// **通用比较**（`TS-40`）：`int`／`bool`／`str` **按值**比较，其余类型报**参照实测**的
/// `TypeError`（`'<' not supported between instances of 'int' and 'str'`）。
///
/// `operator` 模块的比较族与 `COMPARE_OP` **共用同一份实现**（两处各写一份就是两处真相）。
/// `symbol` 取 `"<"`／`"<="`／`"=="`／`"!="`／`">"`／`">="`（照 `cmp_op` 的名字）。
///
/// **浮点尚未接线**（本层浮点类型还在未落地清单里）⇒ 遇到浮点按"别的类型"处理（报实测消息形）。
/// **取集合元素** ✓（第 205 轮）：`set` 与 `frozenset` **同一载荷** ✓（第 236 轮 ✓）⇒ 两边都认 ✓。
pub(crate) fn set_items_of(instance: &Instance, object: NonNull<Header>) -> Option<Vec<NonNull<Header>>> {
    let ty = instance.type_of(object);
    let is_set = Some(ty) == instance.hot_type(HotId::Set) || Some(ty) == instance.hot_type(HotId::FrozenSet);
    if !is_set {
        return None;
    }
    // SAFETY: 类型身份刚确认 ⇒ 载荷就是 `SetObject` ✓。
    Some(unsafe { &*object.as_ptr().cast::<crate::builtin_objects::SetObject>() }.items().to_vec())
}


// ---- `BC-23` 的边界检查（`TS-10`…`TS-13`） ----

/// 渲染一个标签给消息用：类型对象给名字、二元组给 `外[内]`、
/// **union 标签**给 `Union[成员, 成员]`、其余给 `Any`。
///
/// union 标签形态（`TS-46`／`BC-24`）：元组首项是字符串 `"Union"`、其后是成员标签
/// `("Union", 标签, 标签, …)`——成员递归渲染（类型对象／`"Any"`／嵌套 union／`(外, 内)`）；
/// 首项是**类型对象**的二元素元组**不是** union，仍走 `外[内]`（区分逻辑在
/// `protocol::boundary_accepts`）。
pub(crate) fn render_label(instance: &Instance, label: NonNull<Header>) -> String {
    // SAFETY: label 由常量表持有，存活。
    let label_type = unsafe { label.as_ref() }.ty();
    if label_type == instance.hot_type(HotId::Str).expect("str 已登记") {
        // P3-38 S2c：标签文本走安全口径（内部标签是合法 ASCII ⇒ 旧输出不变；代理 ⇒ 有损，不 panic ✓）
        return instance.text_value(label).unwrap_or_default();
    }
    if is_type_object(instance, label_type) {
        return type_name_of(instance, label.cast::<TypeObject>());
    }
    if label_type == instance.hot_type(HotId::Tuple).expect("tuple 已登记") {
        // SAFETY: 类型身份刚确认。
        let parts = unsafe { &*label.as_ptr().cast::<TupleObject>() };
        // `TS-46`／`BC-24`：union 标签 ⇒ `Union[成员, 成员]`（成员用同一函数递归渲染）。
        if let Some(head) = parts.item(0) {
            // SAFETY: 元组元素存活。
            let head_is_union_marker = unsafe { head.as_ref() }.ty() == instance.hot_type(HotId::Str).expect("str 已登记")
                // P3-38 S2c：合法视图比较（WTF-8 不等于内部 ASCII 标签 ✓，不 panic ✓）
                && instance.text_of(head) == Some("Union");
            if head_is_union_marker {
                let members = (1..parts.len())
                    .filter_map(|index| parts.item(index))
                    .map(|member| render_label(instance, member))
                    .collect::<Vec<_>>();
                return format!("Union[{}]", members.join(", "));
            }
        }
        if parts.len() == 2 {
            return format!(
                "{}[{}]",
                render_label(instance, parts.item(0).expect("下标在范围内")),
                render_label(instance, parts.item(1).expect("下标在范围内"))
            );
        }
    }
    "Any".to_owned()
}

/// 类型对象的 `__name__`。
pub(crate) fn type_name_of(instance: &Instance, ty: NonNull<TypeObject>) -> String {
    let _ = instance;
    // SAFETY: ty 由注册表持有。
    unsafe { ty.as_ref() }.name().to_owned()
}

// ---- **`PEP 604`**：`X | None` 与 union 再 `|`（`NB_OR` 的类型/union 语境） ----

/// `NB_OR` 一侧操作数的**类型/union 语境**视图（参照 3.14 实测口径）。
pub(crate) enum OrOperand {
    /// 类型对象 ⇒ 单成员。
    Type(NonNull<Header>),
    /// `types.UnionType` 实例 ⇒ 其 `__args__` 成员（按书写顺序）。
    Union(Vec<NonNull<Header>>),
    /// `None`。**只有**另一边是类型/union 时才当 `NoneType` 用；`None | None` 仍是 `TypeError`。
    NoneValue,
    /// 其余值（`5` 一类）。只在与 union 再 `|` 时成为成员。
    Other(NonNull<Header>),
}

/// 是 `types.UnionType` 实例 ⇒ 取 `__args__` 的成员表（**借用**，不增减引用）；否则 `None`。
pub(crate) fn union_args_of(instance: &Instance, object: NonNull<Header>) -> Option<Vec<NonNull<Header>>> {
    let union_type = instance.hot_type(HotId::UnionType)?;
    // SAFETY: object 是存活对象；类型身份下面刚比过。
    if unsafe { object.as_ref() }.ty() != union_type {
        return None;
    }
    let mapping = mounted_instance_dict(instance, object)?;
    let args = instance.dict_get(mapping, "__args__")?;
    if instance.type_of(args) != instance.hot_type(HotId::Tuple).expect("tuple 已登记") {
        return None;
    }
    // SAFETY: 上面刚确认过是 `tuple`。
    let tuple = unsafe { &*args.as_ptr().cast::<TupleObject>() };
    Some((0..tuple.len()).filter_map(|index| tuple.item(index)).collect())
}

/// 一侧操作数的视图（`None` 先认，因为它既不是类型对象也不是 union）。
pub(crate) fn or_operand(instance: &Instance, object: NonNull<Header>) -> OrOperand {
    if object == instance.singletons().none() {
        return OrOperand::NoneValue;
    }
    if instance.is_type_object(object) {
        return OrOperand::Type(object);
    }
    match union_args_of(instance, object) {
        Some(members) => OrOperand::Union(members),
        None => OrOperand::Other(object),
    }
}

/// 往 union 成员表里加一项：**去重**（参照对成员按 `==` 去重：`int | int` ⇒ `int`，
/// `(int | int) | str` ⇒ `int | str`）+ 自己持一份引用。
pub(crate) fn push_union_member(
    instance: &Instance,
    members: &mut Vec<NonNull<Header>>,
    member: NonNull<Header>,
) -> Result<(), ExecError> {
    for existing in members.iter() {
        if values_equal_public(instance, *existing, member)? {
            return Ok(());
        }
    }
    instance.retain(member);
    members.push(member);
    Ok(())
}

/// 造一个 `types.UnionType` 实例：成员表按给定顺序进 `__args__`（成员是**新引用**，由本函数接手）。
pub(crate) fn new_union_of(instance: &Instance, members: Vec<NonNull<Header>>) -> NonNull<Header> {
    let union_type = instance.hot_type(HotId::UnionType)
        .unwrap_or_else(|| instance.new_attribute_type("UnionType"));
    let object = instance
        .alloc(crate::builtin_objects::AttributeObject::new(
            union_type,
            RefCell::new(Some(instance.new_dict())),
        ))
        .into_raw()
        .cast::<Header>();
    let args = instance.new_tuple(members);
    // `set_attribute_value` 收**借用** ⇒ 交出去的元组引用随后还掉（字典自己持一份）。
    crate::executor::runtime::discard_exec_result(
        instance,
        instance.set_attribute_value(object, "__args__", args),
    );
    release(instance, args);
    object
}

/// `NB_OR` 的 **`PEP 604`** 分支：`X | None`／`None | X`／union 再 `|`。
///
/// 返回 `None` ⇒ 这一对不该按类型/union 处理（落回算术：`1 | 2`、`int | 5` 的 `TypeError` 照旧）。
/// 参照实测（3.14.4）的规则与顺序：
/// * 类型／union 参与的 `|` ⇒ **扁平** union（`int | str | None` 的 `__args__` 是三项）；
/// * `None` 只在与类型/union 同侧时当 `NoneType` 类用；`None | None` 不是 union；
/// * union 再 `|` 会摊平并**去重**；`(int | str) | 5` 这类 union ＋ 任意值也成成员（参照行为）。
pub(crate) fn pep604_union_or(
    instance: &Instance,
    left: NonNull<Header>,
    right: NonNull<Header>,
) -> Result<Option<NonNull<Header>>, ExecError> {
    let left_operand = or_operand(instance, left);
    let right_operand = or_operand(instance, right);
    // 先行排除"没有一方是类型/union"与"裸类型/None 对任意值"的组合 ⇒ 那些必须落回算术报 TypeError。
    match (&left_operand, &right_operand) {
        (OrOperand::Type(_), OrOperand::Other(_))
        | (OrOperand::NoneValue, OrOperand::NoneValue)
        | (OrOperand::NoneValue, OrOperand::Other(_))
        | (OrOperand::Other(_), OrOperand::Type(_))
        | (OrOperand::Other(_), OrOperand::NoneValue)
        | (OrOperand::Other(_), OrOperand::Other(_)) => return Ok(None),
        _ => {}
    }
    let mut members: Vec<NonNull<Header>> = Vec::new();
    let fill = (|| -> Result<(), ExecError> {
    for operand in [left_operand, right_operand] {
        match operand {
            OrOperand::NoneValue => {
                // `None` ⇒ `NoneType` 那个**类**（参照 `__args__` 里就是这个类）。
                let none_type = instance.type_value(instance.singletons().none_type());
                push_union_member(instance, &mut members, none_type)?;
                release(instance, none_type);
            }
            OrOperand::Type(label) => push_union_member(instance, &mut members, label)?,
            OrOperand::Union(items) => {
                for item in items {
                    push_union_member(instance, &mut members, item)?;
                }
            }
            OrOperand::Other(value) => push_union_member(instance, &mut members, value)?,
        }
    }
    Ok(())
    })();
    if let Err(error) = fill {
        for member in members {
            instance.release(member);
        }
        return Err(error);
    }
    // 去重后只剩一个成员 ⇒ 就是那个类型本身（参照：`int | int` 给 `int`）。
    if members.len() == 1 {
        return Ok(members.pop());
    }
    Ok(Some(new_union_of(instance, members)))
}

/// **未捕获异常**的宿主诊断文本（`pa_errmsg` 用）：`<类型名>: <str(exception)>`。
///
/// 参照的未捕获报错尾行就是 `str(exception)` 的口径（`MS-8` 比到这一行）⇒ 用首实参的裸内容
/// （`Instance::exception_message_of`）会漏掉 `KeyError` 的 repr 层：参照 `KeyError: 'missing'`、
/// 本层先前给 `KeyError: missing`。`str` 槽的 KeyError 口径在 `builtin_objects::exception_str`
/// 里已有（单实参 ⇒ 实参 repr）⇒ 这里直接复用，**不改**那个实现。
///
/// 形状核对照 `Instance::exception_message_of`（先核 `BaseException` 子类型与载荷大小，再读载荷）：
/// 核不过 ⇒ **只给类型名**（绝不硬读）。`str` 渲染失败也只是退化成类型名。
pub fn exception_uncaught_text(instance: &Instance, exception: NonNull<Header>) -> String {
    // SAFETY: exception 由调用方保证存活。
    let ty = unsafe { exception.as_ref() }.ty();
    // SAFETY: ty 由注册表持有。
    let type_object = unsafe { ty.as_ref() };
    let type_name = type_object.name();
    let is_exception = instance.hot_type(HotId::BaseException)
        .is_none_or(|base| instance.is_subtype(ty, base));
    if !is_exception
        || type_object.instance_size()
            != core::mem::size_of::<crate::builtin_objects::ExceptionObject>()
    {
        return type_name.to_owned();
    }
    // SAFETY: 形状刚核过（与 `exception_message_of` 同一套检查）。
    match unsafe { crate::builtin_objects::exception_str(exception.as_ptr(), instance) } {
        Ok(text) if !text.is_empty() => format!("{type_name}: {text}"),
        _ => type_name.to_owned(),
    }
}

/// **按对象抛**（`_codecs` 的错误处理器要用：`strict_errors` 就是"原样再抛" ✓）。
///
/// 契约与 [`raise`] 同款：调用方交**一份新引用**（`Err(Raised)` 那一份由派发器接手 ✓），
/// 函数内部再为**实例的待处理异常状态**加一份 ✓。
pub fn raise_object_public(instance: &Instance, exception: NonNull<Header>) -> ExecError {
    raise(instance, exception)
}

pub(crate) fn line_at_offset(code: &CodeObject, offset: usize) -> u32 {
    let mut decoder = crate::decode::Decoder::new(code.code());
    let mut ordinal = 0usize;
    while let Ok(Some(instruction)) = decoder.next_instruction() {
        if instruction.offset == offset {
            // **`BC-4` 扩**后行号也可缺失（合成指令）⇒ 缺失时落到 `firstlineno`（与参照的
            // `PyCode_Addr2Line` 对无行条目一致地"不冒充行号"）
            if let Some((Some(line), _, _, _)) = code.positions().get(ordinal) {
                return *line;
            }
            break;
        }
        ordinal += 1;
    }
    code.firstlineno() as u32
}

// ---- `BC-56` 的消息：**逐条实测**（禁止手写近似文本，见 tests/calls.rs 的记录）----

/// 取一个 `str` 对象的文本（关键字实参的名字要用它）。
///
/// **失败 ⇒ 参照的 `TypeError: keywords must be strings`** ✓（round 50）：先前报
/// `Unsupported`（状态 5，整个文件中止 ✗）—— `f(**{1: 2})` 与
/// `f(**<keys() 含非 str 的映射>)` 都是这条 ✓（`test_extcall` 的 doctest 钉住）。
pub(crate) fn str_text(instance: &Instance, raw: NonNull<Header>, _opcode: u8) -> Result<String, ExecError> {
    if let Some(text) = instance.text_of(raw) {
        return Ok(text.to_owned());
    }
    // **`str` 子类**（round 50）：`text_of` 只认"恰是 `str`" ✗ —— 参照的关键字名**接受子类** ✓
    // （`class S(str)` 作 `**{S("a"): 1}` 的键 ✓）。载荷同构 ⇒ 直接取 WTF-8 文本 ✓。
    if instance.is_str_object(raw) {
        // SAFETY: 刚确认是 `str` 族（载荷同布局）。
        let bytes = unsafe { &*raw.as_ptr().cast::<crate::StrObject>() }.wtf8_bytes();
        return Ok(match core::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => crate::wtf8::to_string_lossy(bytes),
        });
    }
    Err(instance.raise_builtin_error("TypeError", "keywords must be strings"))
}

/// 取函数对象的位置默认值（**借用**，需要时自行 incref）。
/// 函数对象的闭包（**cell 列表**；每项是**借用**的裸引用，不新增引用）。
pub(crate) fn function_closure(instance: &Instance, callable: NonNull<Header>) -> Vec<NonNull<Header>> {
    // SAFETY: 调用方保证 callable 是存活对象；类型身份在调用路径已确认。
    let object = unsafe { &*callable.as_ptr().cast::<FunctionObject>() };
    let _ = instance;
    object.closure()
}

/// **`BC-56`**：把实参绑进局部槽；返回长度 ＝ `co_nlocals` 的槽数组（**新引用**）。
///
/// 顺序与报错类别都按 `BC-56`：仅位置 → 位置或关键字 → `*args` → 仅关键字 → `**kwargs`；
/// 四类错误各成一个 [`ExecError`]（参照实现的**消息**已实测记录在案，等异常对象接线后再原样产出）。
#[allow(clippy::too_many_arguments)]
/// **槽级追踪** ✓（第 653 轮，门控 `PYAWA_SLOT_TRACE="函数名:槽号"`）：把某函数某槽的**每一次读／写**
/// 按**发生顺序**打出来 ✓（句首是动作 ✓）—— 用来夹"先读后写"这类**控制流分岔** ✓
///（`Lib/re._parser._parse` 的槽 14 就是靠它定位 ✓）。不设这个环境变量时**零开销** ✓（只多一次查表 ✓）。
/// **`PYAWA_SLOT_TRACE` 是否启用**（round 250 性能，A2-5）：`execute` 入口查**一次**，
/// 之后 `LOAD_FAST`／`STORE_FAST` 只判一个 `bool` ✓（先前每条指令都要 `OnceLock::get_or_init` ✗）。
pub(crate) fn slot_trace_enabled() -> bool {
    static SLOT_TRACE: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
    SLOT_TRACE
        .get_or_init(|| std::env::var_os("PYAWA_SLOT_TRACE"))
        .is_some()
}

pub(crate) fn slot_trace(instance: &Instance, code: &crate::CodeObject, slot: usize, action: &str) {
    // 只有 `slot_trace_enabled()` 为真才会进来 ✓（环境变量进程内只读一次 ✓）。
    static SLOT_TRACE: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
    let Some(wanted) = SLOT_TRACE
        .get_or_init(|| std::env::var_os("PYAWA_SLOT_TRACE"))
        .as_ref()
    else {
        return;
    };
    let wanted = wanted.to_string_lossy();
    let mut parts = wanted.splitn(2, ':');
    let (Some(name), Some(number)) = (parts.next(), parts.next()) else {
        return;
    };
    if name != code.name() || number.parse::<usize>() != Ok(slot) {
        return;
    }
    eprintln!(
        "[slot] {} name={} 槽={} 站点={} 局部={:?}",
        action,
        code.name(),
        slot,
        instance.current_site(),
        code.varname(slot).unwrap_or("?")
    );
}

pub(crate) fn bind_arguments(
    instance: &Instance,
    code: &CodeObject,
    args: Vec<NonNull<Header>>,
    kwargs: Vec<(NonNull<Header>, NonNull<Header>)>,
    defaults: &[NonNull<Header>],
    kwdefaults: Option<NonNull<Header>>,
    opcode: u8,
    locals: &mut Vec<Option<NonNull<Header>>>,
) -> Result<(), ExecError> {
    locals.clear();
    locals.resize(code.nlocals(), None);
    let argcount = code.argcount();
    let kwonly = code.kwonlyargcount();
    let mut args = args.into_iter();

    // ① 位置实参填进前 `argcount` 个槽
    let mut given = 0usize;
    for slot in 0..argcount {
        match args.next() {
            Some(value) => {
                locals[slot] = Some(value);
                given += 1;
            }
            None => break,
        }
    }

    // ② 多出来的位置实参：收进 `*args`，否则报错
    let extra: Vec<NonNull<Header>> = args.collect();
    // **`*args` 必须无条件绑定** ✓（第 277 轮真 bug ✗）：先前整块写在 `if !extra.is_empty()` **里面** ✗
    // ⇒ **没有多余位置实参时那一格从不绑** ✗ ⇒ 函数体里一读就是"未绑定局部" ✓（CPython 会绑空元组 ✓）。
    // 实测：`def f(a, *p): return len(p)` 调 `f(1)` ⇒ 参照 `0`、本层报未绑定 ✗；
    // `Lib/posixpath.py` 的 `join(a, *p)` 与 `import site` 都撞在它上面 ✓。
    if code.has_varargs() {
        let varargs_slot = argcount + kwonly;
        // **不许 panic** ✓（task-22 第 3 轮加固 ✗）：`nlocals` 若没把 `*args` 槽算进去 ✗
        // （编译器那一半的 bug ✓），先前这里**直接下标** ⇒ Rust panic ✓
        // （实测 `import concurrent.futures.thread` 就是这么炸的 ✓ —— 报错变成**空消息** ✓）。
        // 这里改成**如实报一条 `TypeError`**（带函数名与槽位数 ✓），把 panic 换成能定位的错 ✓。
        if varargs_slot >= locals.len() {
            let release_all = |values: Vec<NonNull<Header>>| {
                for value in values {
                    release(instance, value);
                }
            };
            release_all(extra);
            for slot in locals.iter_mut().filter_map(Option::take) {
                release(instance, slot);
            }
            let message = format!(
                "内部缺陷：{} 的 `*args` 槽 {} 超出 nlocals {}（编译器没把该槽算进 varnames）",
                code.name(),
                varargs_slot,
                locals.len()
            );
            return Err(raise_builtin(instance, "TypeError", &message));
        }
        // **OM-23**：没有多余实参时这个元组是空的 ⇒ 走单例
        locals[varargs_slot] = Some(instance.new_tuple(extra));
    } else if !extra.is_empty() {
        let release_all = |values: Vec<NonNull<Header>>| {
            for value in values {
                release(instance, value);
            }
        };
        let extra_count = extra.len();
        release_all(extra);
        for slot in locals.iter_mut().filter_map(Option::take) {
            release(instance, slot);
        }
        // **多给的位置实参 ＋ 已给的仅关键字实参**（round 63）：参照报文尾巴两者都报 ✓。
        let keyword_only_given = kwargs
            .iter()
            .filter(|(name, _)| {
                match str_text(instance, *name, opcode) {
                    Ok(text) => (0..kwonly)
                        .any(|offset| code.varname(argcount + offset) == Some(text.as_str())),
                    Err(error) => {
                        crate::executor::runtime::discard_error(instance, &error);
                        false
                    }
                }
            })
            .count();
        let message = message_too_many(
            code.qualname(),
            argcount,
            argcount - defaults.len(),
            // **多出来的位置实参有几个就报几个** ✓（round 63 真 bug 修 ✗：先前写死 `given + 1`
            // ⇒ `f(1, 2, 3)` 报 "but 1 was given" ✗；`test_extcall` 实测 ✓）。
            given + extra_count,
            keyword_only_given,
        );
        return Err(raise_builtin(instance, "TypeError", &message));
    }

    // ③ 关键字实参
    // **形参名 ⇒ 槽位的快查表**（round 71，性能）：先前每个关键字实参都线性扫 `varnames` ✗
    // ⇒ `_replace(**{150k 个字段})` 之流是 O(n²) ✗（`test_collections.test_large_size` 的超时源）。
    // 只在大参数量时建表 ✓（普通调用仍走线性小表 ✓）。
    let slot_index: Option<std::collections::HashMap<&str, usize>> =
        if kwargs.len() > 8 || argcount + kwonly > 64 {
            let mut map = std::collections::HashMap::with_capacity(argcount + kwonly);
            for slot in 0..argcount {
                if let Some(name) = code.varname(slot) {
                    map.entry(name).or_insert(slot);
                }
            }
            for offset in 0..kwonly {
                if let Some(name) = code.varname(argcount + offset) {
                    map.entry(name).or_insert(argcount + offset);
                }
            }
            Some(map)
        } else {
            None
        };
    // **位置实参被跳过的起手**：位置匹配要跳过仅位置形参之后的……（原逻辑不变 ✓）
    let mut collected: Vec<(NonNull<Header>, NonNull<Header>)> = Vec::new();
    for (name, value) in kwargs {
        let text = match str_text(instance, name, opcode) {
            Ok(text) => text,
            Err(error) => {
                release(instance, name);
                release(instance, value);
                for slot in locals.iter_mut().filter_map(Option::take) {
                    release(instance, slot);
                }
                return Err(error);
            }
        };

        let (positional_hit, keyword_hit) = match slot_index.as_ref() {
            Some(index) => match index.get(text.as_str()) {
                Some(slot) if *slot < argcount => (Some(*slot), None),
                Some(slot) => (None, Some(*slot)),
                None => (None, None),
            },
            None => (
                (0..argcount).find(|slot| code.varname(*slot) == Some(text.as_str())),
                (0..kwonly)
                    .find(|offset| code.varname(argcount + offset) == Some(text.as_str()))
                    .map(|offset| argcount + offset),
            ),
        };

        let outcome = if let Some(slot) = positional_hit {
            if slot < code.posonlyargcount() {
                // **仅位置形参不能用关键字传；但函数有 `**kwargs` ⇒ 归到 kwargs**（round 213 真 bug 修 ✗）：
                // 参照口径 `def f(self, /, **kw): f(self=1)` ⇒ `kw['self']==1` ✓（不是 TypeError ✓）。
                // 先前一律报错 ✗ ⇒ `Counter(self=42)` 报
                // `__init__() got some positional-only arguments passed as keyword arguments: 'self'` ✗
                //（`test_collections.TestCounter.test_init` ✓）。
                if code.has_varkeywords() {
                    collected.push((name, value));
                    Ok(())
                } else {
                    release(instance, value);
                    release(instance, name);
                    Err(raise_builtin(
                        instance,
                        "TypeError",
                        &message_positional_only(code.name(), std::slice::from_ref(&text)),
                    ))
                }
            } else if locals[slot].is_some() {
                release(instance, value);
                release(instance, name);
                Err(raise_builtin(
                    instance,
                    "TypeError",
                    &message_duplicate(code.qualname(), &text),
                ))
            } else {
                locals[slot] = Some(value);
                release(instance, name);
                Ok(())
            }
        } else if let Some(slot) = keyword_hit {
            if locals[slot].is_some() {
                release(instance, value);
                release(instance, name);
                Err(raise_builtin(
                    instance,
                    "TypeError",
                    &message_duplicate(code.qualname(), &text),
                ))
            } else {
                locals[slot] = Some(value);
                release(instance, name);
                Ok(())
            }
        } else if code.has_varkeywords() {
            collected.push((name, value));
            Ok(())
        } else {
            release(instance, value);
            release(instance, name);
            Err(raise_builtin(
                instance,
                "TypeError",
                &message_unexpected_keyword(code.qualname(), &text),
            ))
        };

        if let Err(error) = outcome {
            for (key, item) in collected {
                release(instance, key);
                release(instance, item);
            }
            for slot in locals.iter_mut().filter_map(Option::take) {
                release(instance, slot);
            }
            return Err(error);
        }
    }

    // ④ 位置形参的默认值（对齐到**尾部**若干位置参数）；缺的一并报出来（参照实现如此）
    let mut missing_positional: Vec<String> = Vec::new();
    for slot in 0..argcount {
        if locals[slot].is_some() {
            continue;
        }
        let from_end = argcount - slot;
        if from_end <= defaults.len() {
            let value = defaults[defaults.len() - from_end];
            // SAFETY: 默认值由函数对象持有，存活。
            unsafe { instance.incref_object(value.as_ptr()) };
            locals[slot] = Some(value);
        } else {
            missing_positional.push(code.varname(slot).unwrap_or("<unknown>").to_owned());
        }
    }
    if !missing_positional.is_empty() {
        for (key, item) in collected {
            release(instance, key);
            release(instance, item);
        }
        for slot in locals.iter_mut().filter_map(Option::take) {
            release(instance, slot);
        }
        let message = message_missing(code.qualname(), &missing_positional, false);
        return Err(raise_builtin(instance, "TypeError", &message));
    }

    // ⑤ 仅关键字形参：先看默认值，缺了一并报出来
    let mut missing_keyword_only: Vec<String> = Vec::new();
    for offset in 0..kwonly {
        let slot = argcount + offset;
        if locals[slot].is_some() {
            continue;
        }
        let name = code.varname(slot).unwrap_or("<unknown>").to_owned();
        let mut found = None;
        if let Some(mapping) = kwdefaults {
            // SAFETY: mapping 由函数对象持有。
            let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
            let name_object = instance.alloc(StrObject::new(instance.singletons().str_type(), name.clone()));
            let name_raw = name_object.as_ptr().cast::<Header>();
            let position = dict
                .find_live_position_checked(|existing| values_equal(instance, existing, name_raw))?;
            if let Some(position) = position {
                found = dict.entry(position).map(|(_, value)| value);
            }
        }
        match found {
            Some(value) => {
                // SAFETY: 默认值由 kwdefaults 持有。
                unsafe { instance.incref_object(value.as_ptr()) };
                locals[slot] = Some(value);
            }
            None => missing_keyword_only.push(name),
        }
    }
    if !missing_keyword_only.is_empty() {
        for (key, item) in collected {
            release(instance, key);
            release(instance, item);
        }
        for slot in locals.iter_mut().filter_map(Option::take) {
            release(instance, slot);
        }
        let message = message_missing(code.qualname(), &missing_keyword_only, true);
        return Err(raise_builtin(instance, "TypeError", &message));
    }

    // ⑥ `**kwargs`
    if code.has_varkeywords() {
        let slot = argcount + kwonly + usize::from(code.has_varargs());
        // **不许 panic** ✓（与上面 `*args` 那条同款加固 ✓）：槽位越界 ⇒ 如实报一条 `TypeError` ✓。
        if slot >= locals.len() {
            for (key, item) in collected {
                release(instance, key);
                release(instance, item);
            }
            for value in locals.iter_mut().filter_map(Option::take) {
                release(instance, value);
            }
            let message = format!(
                "内部缺陷：{} 的 `**kwargs` 槽 {} 超出 nlocals {}（varnames={:?}）",
                code.name(),
                slot,
                locals.len(),
                code.varnames
            );
            return Err(raise_builtin(instance, "TypeError", &message));
        }
        let dict = instance.alloc(DictObject::new(
            instance.hot_type(HotId::Dict).expect("dict 已登记"),
            RefCell::new(collected),
        ));
        locals[slot] = Some(dict.into_raw().cast::<Header>());
    } else if !collected.is_empty() {
        for (key, item) in collected {
            release(instance, key);
            release(instance, item);
        }
    }

    Ok(())
}

/// 为 code object 现取一个 [`Owned`] 守卫（**新增一份引用**）。
pub(crate) fn own_code<'a>(instance: &'a Instance, header: NonNull<Header>) -> Owned<'a, CodeObject> {
    // SAFETY: header 指向本实例的存活 code object；这里新增一份引用交给守卫。
    unsafe { instance.incref_object(header.as_ptr()) };
    Owned::new(header.cast::<CodeObject>(), instance)
}

