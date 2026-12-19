// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`TS-44`**：语义走**属性通道**——先查类型字典里的同名 dunder（返回 `str` 的文本），
/// 查不到就返回 `None`（调用方落到原生槽位／默认实现）。
pub(crate) fn dunder_text(
    instance: &Instance,
    value: NonNull<Header>,
    name: &str,
    opcode: u8,
) -> Result<Option<String>, ExecError> {
    let found = match attribute_lookup(instance, value, name) {
        Ok(found) => found,
        Err(error) => {
            // **探针丢异常要还引用**（round 198 真泄漏修 ✗）。
            crate::executor::runtime::discard_error(instance, &error);
            return Ok(None);
        }
    };
    let (callable, this) = match found {
        Attribute::Method { function, this } => (function, this),
        Attribute::Value(method) | Attribute::Owned(method) => (method, value),
    };
    let result = call_callable(instance, callable, Some(this), Vec::new(), Vec::new(), opcode)?;
    // SAFETY: result 是新引用，存活。
    let result_type = unsafe { result.as_ref() }.ty();
    if !instance.is_subtype(result_type, instance.singletons().str_type()) {
        // 实测：`TypeError: __str__ returned non-string (type int)`
        // SAFETY: 类型名由注册表持有。
        let type_name = unsafe { result_type.as_ref() }.name();
        release(instance, result);
        let message = format!("{name} returned non-string (type {type_name})");
        return Err(raise_builtin(instance, "TypeError", &message));
    }
    // P3-38 S2c：dunder 返回的 str 走安全口径（WTF-8 ⇒ 有损文本，不 panic ✓）
    let text = instance.text_value(result).unwrap_or_default();
    release(instance, result);
    Ok(Some(text))
}

/// `ascii()` 的转义：非 ASCII 字符按 `\xNN`／`\uNNNN`／`\UNNNNNNNN` 写出来。
pub(crate) fn escape_non_ascii(text: &str) -> String {
    let mut out = String::new();
    for character in text.chars() {
        if character.is_ascii() {
            out.push(character);
            continue;
        }
        let code = character as u32;
        if code <= 0xFF {
            out.push_str(&format!("\\x{code:02x}"));
        } else if code <= 0xFFFF {
            out.push_str(&format!("\\u{code:04x}"));
        } else {
            out.push_str(&format!("\\U{code:08x}"));
        }
    }
    out
}

/// 边界检查：`CHECK_BOUNDARY_IN` 查**入参**、`CHECK_BOUNDARY_OUT` 查**返回值**。
///
/// * 归责方向（`TS-10`）：入参失败归**调用方**、返回值失败归**被调用方**——消息里带方向，
///   捕获方能区分（`TS-12`）
/// * 签名条目（`BC-24`）：`oparg` 是**常量表下标**，常量**必须**是**标签元组**。
///   `IN` 按顺序比对帧的局部槽 `0..`（形参），`OUT` 比对**栈顶**（**不**弹出——后面紧跟
///   `RETURN_VALUE`）
/// * 标签形态：类型对象 ⇒ 子类型判定（`TS-29`）；字符串 `"Any"` ⇒ 双向相容（`TS-28`）；
///   union 标签 `("Union", 成员…)` ⇒ **任一成员**相容即可（`TS-46`；形态定义见 `BC-24`）；
///   二元组 `(外类型, 内标签)` ⇒ 只看**外类型**（`TS-13` 默认浅层；`TS-31` 的深层档位随后补，
///   `TS-30` 的不变性因此只体现在外类型上）
/// * 失败抛 `TypeBoundaryError`，消息含 `TS-11` 的四要素：方向、期望、实际、位置（文件名＋行号）
pub(crate) fn boundary_check(
    instance: &Instance,
    frame: &Frame,
    oparg: u8,
    opcode: u8,
) -> Result<(), ExecError> {
    let code_raw = frame.code().ok_or(ExecError::Unsupported {
        opcode,
        what: "边界检查需要 code object",
    })?;
    // SAFETY: 帧持有一份 code object 引用，存活。
    let code = unsafe { &*code_raw.as_ptr().cast::<CodeObject>() };
    let signature = code.constant(oparg as usize).ok_or(ExecError::Unsupported {
        opcode,
        what: "边界检查的签名条目下标越界",
    })?;
    // SAFETY: 常量由常量表持有，存活。
    let signature_type = unsafe { signature.as_ref() }.ty();
    if signature_type != instance.hot_type(HotId::Tuple).expect("tuple 已登记") {
        return Err(ExecError::Unsupported {
            opcode,
            what: "边界检查的签名条目必须是标签元组（编译器保证）",
        });
    }
    // SAFETY: 类型身份刚确认。
    let labels = unsafe { &*signature.as_ptr().cast::<TupleObject>() };
    let incoming = opcode == opcode_of("CHECK_BOUNDARY_IN") as u8;
    let mut checked = 0usize;
    for index in 0..labels.len() {
        let label = labels.item(index).expect("下标在范围内");
        let actual = if incoming {
            // 形参不够（实参更少）时没有可查的值 ⇒ 交给调用绑定那条路去报错
            match frame.local(index) {
                Ok(Some(value)) => value,
                _ => continue,
            }
        } else {
            // 返回值在栈顶：**不**弹出
            let value = frame.peek(instance).map_err(|_| ExecError::Unsupported {
                opcode,
                what: "边界检查要在栈顶取值，但栈是空的",
            })?;
            if index + 1 < labels.len() {
                // `OUT` 的签名条目只有一个标签；多给了就按"取第一个"处理会悄悄放行 ⇒ 如实报错
                return Err(ExecError::Unsupported {
                    opcode,
                    what: "返回值边界检查的签名条目只能是**一个**标签",
                });
            }
            value
        };
        checked += 1;
        if boundary_accepts(instance, actual, label) {
            continue;
        }
        // SAFETY: actual 是存活对象。
        let actual_name = type_name_of(instance, unsafe { actual.as_ref() }.ty());
        let expected = render_label(instance, label);
        let line = line_at_offset(code, frame.instruction_pointer());
        let direction = if incoming { "argument" } else { "return" };
        let message = format!(
            "{direction} boundary check failed: expected {expected}, got {actual_name} \
             ({}: line {line})",
            code.filename()
        );
        return Err(raise_builtin(instance, "TypeBoundaryError", &message));
    }
    let _ = checked;
    Ok(())
}

/// `TS-47` 的**运行期**赋值检查：`CHECK_ASSIGNMENT`（`BC-65`）。
///
/// * oparg（`BC-65`）是**常量表下标**，常量**必须**是**单标签元组**——标签形态与
///   `CHECK_BOUNDARY_*` 完全一致（类型对象／`"Any"`／`(外, 内)`／union，`BC-24`），因此**复用**
///   [`boundary_accepts`] 的相容判定（`TS-28`…`TS-31`／`TS-13`）
/// * 被检查的是**栈顶**（即将赋给已标注变量的值）：读而**不**弹出——后面那条
///   `STORE_FAST`／`STORE_NAME` 还要用它
/// * 失败抛 `TypeAssignmentError`（`TS-47`：`TypeError` 的子类；与 `TS-12` 的
///   `TypeBoundaryError` **同族、分工不同**），消息含 expected、got 与位置（文件名＋行号）
pub(crate) fn assignment_check(
    instance: &Instance,
    frame: &Frame,
    oparg: usize,
    opcode: u8,
) -> Result<(), ExecError> {
    let code_raw = frame.code().ok_or(ExecError::Unsupported {
        opcode,
        what: "赋值检查需要 code object",
    })?;
    // SAFETY: 帧持有一份 code object 引用，存活。
    let code = unsafe { &*code_raw.as_ptr().cast::<CodeObject>() };
    let label = code.constant(oparg).ok_or(ExecError::Unsupported {
        opcode,
        what: "赋值检查的标签下标越界",
    })?;
    // SAFETY: 常量由常量表持有，存活。
    let label_type = unsafe { label.as_ref() }.ty();
    if label_type != instance.hot_type(HotId::Tuple).expect("tuple 已登记") {
        return Err(ExecError::Unsupported {
            opcode,
            what: "赋值检查的标签常量必须是单标签元组（编译器保证）",
        });
    }
    // SAFETY: 类型身份刚确认。
    let labels = unsafe { &*label.as_ptr().cast::<TupleObject>() };
    if labels.len() != 1 {
        return Err(ExecError::Unsupported {
            opcode,
            what: "赋值检查的标签元组只能有**一个**标签",
        });
    }
    let expected_label = labels.item(0).expect("下标在范围内");
    // 栈顶**不**弹出：紧随的存储指令还要写它。
    let actual = frame.peek(instance).map_err(|_| ExecError::Unsupported {
        opcode,
        what: "赋值检查要在栈顶取值，但栈是空的",
    })?;
    if boundary_accepts(instance, actual, expected_label) {
        return Ok(());
    }
    // SAFETY: actual 是存活对象。
    let actual_name = type_name_of(instance, unsafe { actual.as_ref() }.ty());
    let expected = render_label(instance, expected_label);
    let line = line_at_offset(code, frame.instruction_pointer());
    let message = format!(
        "assignment check failed: expected {expected}, got {actual_name} ({}: line {line})",
        code.filename()
    );
    Err(raise_builtin(instance, "TypeAssignmentError", &message))
}

/// **`TS-46`／union 标签**的形态判定：`("Union", 成员…)` —— 元组且**首项是字符串 `"Union"`**。
///
/// * 是 union ⇒ 返回那个元组（首项 `"Union"`、其后 ≥1 个成员标签）。
/// * 不是 union ⇒ `None`。**两种元组形态靠首项的类型区分**：首项是**类型对象**的是既有复合标签
///   `(外, 内)`（`TS-31` 深层档位），首项是**字符串** `"Union"` 的才是 union——所以既有复合标签
///   的语义（含 `elements_accepted` 的内层递归）**不受影响**。
///
/// 首项判**字符串值**（不是"任意 str"）：别的字符串首项（如 `("Any", int)`）仍按原来的未知标签拒绝。
pub(crate) fn union_members<'a>(instance: &Instance, label: NonNull<Header>) -> Option<&'a TupleObject> {
    // SAFETY: label 由常量表／栈持有，存活；返回的引用只在本次判定内使用。
    let label_type = unsafe { label.as_ref() }.ty();
    if label_type != instance.hot_type(HotId::Tuple).expect("tuple 已登记") {
        return None;
    }
    // SAFETY: 类型身份刚确认。
    let parts = unsafe { &*label.as_ptr().cast::<TupleObject>() };
    let head = parts.item(0)?;
    // SAFETY: 元组元素存活。
    if unsafe { head.as_ref() }.ty() != instance.hot_type(HotId::Str).expect("str 已登记") {
        return None;
    }
    // P3-38 S2c：内部标签名比较走**合法视图**（WTF-8 ⇒ `None` ⇒ 不等于 ASCII 常量 ⇒ 安全返回 ✓）
    // SAFETY: 类型身份刚确认。
    if instance.text_of(head) != Some("Union") {
        return None;
    }
    Some(parts)
}

/// 一条标签是否接受这个**实际值**（`TS-28`…`TS-30`／`TS-13` 的浅层口径）。
pub(crate) fn boundary_accepts(instance: &Instance, actual: NonNull<Header>, label: NonNull<Header>) -> bool {
    // SAFETY: actual 由调用方保证存活。
    let actual_type = unsafe { actual.as_ref() }.ty();
    // SAFETY: label 由常量表持有，存活。
    let label_type = unsafe { label.as_ref() }.ty();
    if label_type == instance.hot_type(HotId::Str).expect("str 已登记") {
        // P3-38 S2c：WTF-8 标签不可能是内部 ASCII 标签 ⇒ 合法视图比较即安全 ✓
        return instance.text_of(label) == Some("Any");
    }
    // **`TS-46`**：union 标签（`T?` ＝ `T | None` 的运行期形态）——**任一成员**接受即接受。
    // 成员可递归：类型对象／`"Any"`／嵌套 union／既有 `(外, 内)` 复合标签（成员级语义照旧）。
    if let Some(members) = union_members(instance, label) {
        // 首项之后必须**至少一个**成员（接口契约）；只有首项的畸形标签不放行。
        return (1..members.len())
            .filter_map(|index| members.item(index))
            .any(|member| boundary_accepts(instance, actual, member));
    }
    if is_type_object(instance, label_type) {
        // SAFETY: label 是类型对象。
        let expected = label.cast::<TypeObject>();
        return instance.is_subtype(actual_type, expected);
    }
    if label_type == instance.hot_type(HotId::Tuple).expect("tuple 已登记") {
        // SAFETY: 类型身份刚确认。
        let parts = unsafe { &*label.as_ptr().cast::<TupleObject>() };
        if parts.len() != 2 {
            return false;
        }
        let outer = parts.item(0).expect("下标在范围内");
        let inner = parts.item(1).expect("下标在范围内");
        if !is_type_object(instance, unsafe { outer.as_ref() }.ty()) {
            return false;
        }
        if !instance.is_subtype(actual_type, outer.cast::<TypeObject>()) {
            return false;
        }
        // **`TS-31` 的深层档位**：标签**带了内层**就递归比元素。浅层编译只发**裸**类型标签
        // （见 `compile::CheckTier`），所以这条分支只在深层产物里出现——`TS-13` 的
        // "默认浅层"因此是**代码生成**的结果，而不是运行期开关。
        return elements_accepted(instance, actual, actual_type, inner);
    }
    false
}

/// **`TS-31`**：容器元素逐个比（深层档位）。只深入**恰好是** `list`／`tuple` 的实际值——
/// 别的容器（子类、`dict` 等）没有统一的元素视图，**放行**并在文档里写明这条边界。
pub(crate) fn elements_accepted(
    instance: &Instance,
    actual: NonNull<Header>,
    actual_type: NonNull<TypeObject>,
    inner: NonNull<Header>,
) -> bool {
    if actual_type == instance.hot_type(HotId::List).expect("list 已登记") {
        // SAFETY: 类型身份刚确认。
        let list = unsafe { &*actual.as_ptr().cast::<crate::ListObject>() };
        return (0..list.len()).all(|index| {
            list.item(index)
                .map(|item| boundary_accepts(instance, item, inner))
                .unwrap_or(true)
        });
    }
    if actual_type == instance.hot_type(HotId::Tuple).expect("tuple 已登记") {
        // SAFETY: 同上。
        let tuple = unsafe { &*actual.as_ptr().cast::<TupleObject>() };
        return (0..tuple.len()).all(|index| {
            tuple
                .item(index)
                .map(|item| boundary_accepts(instance, item, inner))
                .unwrap_or(true)
        });
    }
    true
}

// --------------------------------------------------------------------------- #
// **类型级描述符安装**（`P3-17` 同族 ＋ `functools.wraps.__name__` 的正路）
// --------------------------------------------------------------------------- #
//
// 内建类型的"方法面"分两处：`OM-11` 的 `getattr` 槽（实例属性）＋**类型字典**（描述符协议）。
// 后者的既有安装点全在 `pyawa-stdlib` 的 `builtins_module`（`function.__get__`、
// `property.__get__`、各类型 `__new__` …）；本次新增的四族描述符
// （function 的可写 getset、property 的 `__set__`／`__delete__`、
// staticmethod／classmethod 的 `__get__`）集中在**这里**做一个**幂等安装器** ✓，
// 由 `builtins_module::build` **追加一行**调用 ✓。
//
// 为什么描述符的 native 实现在 core、安装器也在 core：`FunctionObject` 的覆盖字段与
// `AttributeObject` 的 `_kind` 都是 core 的私有载荷 ✓ ⇒ stdlib 只负责"建 `builtins` 时调一下" ✓
// （依赖方向不变：stdlib → core ✓）。

/// 函数可写属性的描述符类型名。
///
/// **如实登记（方案 A 的类别偏差）**：参照里 `function.__dict__['__name__']` 的类型是
/// `getset_descriptor`（`__doc__` 是 `member_descriptor`），本层四合一用自建类型 ⇒
/// `type(f.__class__.__dict__['__name__']).__name__` 与参照**不同** ✗；语义面（可写、
/// 数据描述符、错误文案）逐条对齐 ✓。抽例**不钉** `type(...)` 类别 ✓。
pub const FUNCTION_ATTRIBUTE_DESCRIPTOR_TYPE: &str = "function_attribute_descriptor";

/// 造一个原生函数对象（类型字典里的"方法"用 ✓；借用者负责交一份新引用 ✓）。
pub(crate) fn descriptor_native(
    instance: &Instance,
    name: &'static str,
    handler: crate::NativeFn,
) -> NonNull<Header> {
    let ty = instance.hot_type(HotId::BuiltinFunctionOrMethod)
        .expect("builtin_function_or_method 在引导期已登记");
    instance
        .alloc(crate::BuiltinFunctionObject::new(
            ty,
            name,
            core::cell::Cell::new(handler),
        ))
        .into_raw()
        .cast::<Header>()
}

/// 幂等：把 `handler` 装进 `ty` **自己的**类型字典（已有自己的就跳过 ✓）。
pub(crate) fn install_type_method(
    instance: &Instance,
    ty: NonNull<TypeObject>,
    name: &'static str,
    handler: crate::NativeFn,
) {
    if instance
        .type_lookup_owner(ty, name)
        .is_some_and(|(owner, _)| owner == ty)
    {
        return;
    }
    let native = descriptor_native(instance, name, handler);
    instance.set_type_attribute(ty, name, native);
}

/// **function 的四个可写属性**：把 `getset` 数据描述符装进 `function` 的类型字典 ✓
/// （`f.__name__ = …` 走 `instance_attribute_set` 的数据描述符分支 ⇒ 调这里的 `__set__` ✓）。
pub(crate) fn install_function_attribute_descriptors(instance: &Instance) {
    let Some(function_type) = instance.hot_type(HotId::Function) else {
        return;
    };
    // 幂等哨兵：`function` **自己的**命名空间里已经有 `__name__` 就不再装 ✓。
    if instance
        .type_lookup_owner(function_type, "__name__")
        .is_some_and(|(owner, _)| owner == function_type)
    {
        return;
    }
    let descriptor_type = match instance.type_named(FUNCTION_ATTRIBUTE_DESCRIPTOR_TYPE) {
        Some(existing) => existing,
        None => instance.new_attribute_type(FUNCTION_ATTRIBUTE_DESCRIPTOR_TYPE),
    };
    install_type_method(
        instance,
        descriptor_type,
        "__get__",
        crate::builtin::function::function_attribute_descriptor_get as crate::NativeFn,
    );
    install_type_method(
        instance,
        descriptor_type,
        "__set__",
        crate::builtin::function::function_attribute_descriptor_set as crate::NativeFn,
    );
    install_type_method(
        instance,
        descriptor_type,
        "__delete__",
        crate::builtin::function::function_attribute_descriptor_delete as crate::NativeFn,
    );
    for (attribute, kind) in [
        ("__name__", "name"),
        ("__qualname__", "qualname"),
        ("__doc__", "doc"),
        ("__module__", "module"),
        ("__defaults__", "defaults"),
        ("__kwdefaults__", "kwdefaults"),
        // **`__annotate__` 暂不装** ✗（`P3-17` 如实登记）：参照里它也可写，但本层 `cell` 对象
        // 还没有 `cell_contents`（`Lib/dataclasses.py:1298` 的 slots 路径要用它 ✗）⇒ 一旦
        // `fn.__annotate__ = …` 真的写进字段，`dataclasses` 的 `_update_func_cell_for__class__`
        // 就会踩到那个缺口 ⇒ `import asyncio`（`asyncio.graph` 的 `slots=True` dataclass）
        // 当场 `AttributeError: 'cell' object has no attribute 'cell_contents'` ✗。
        // 保持 HEAD 的"写进实例字典、读仍落到 code/字段默认值"的旧行为，直到 cell 面接线 ✓。
    ] {
        // 描述符实例的 `_kind` 存在**内联属性字典**里 ✓（与 `getset_descriptor` 的既有手法同形 ✓）。
        let kind_mapping = instance.new_dict();
        let kind_text = instance.new_str(kind);
        // `dict_set` 是**借用**口径（自己另存一份 ✓）⇒ 交出去之后这份要还 ✓（`OM-16`）。
        instance.dict_set(kind_mapping, "_kind", kind_text);
        // SAFETY: kind_text 是上面刚造的新引用、字典已另存一份。
        unsafe { instance.release_object(kind_text.as_ptr()) };
        let descriptor = instance.alloc(crate::AttributeObject::new(
            descriptor_type,
            RefCell::new(Some(kind_mapping)),
        ));
        instance.set_type_attribute(
            function_type,
            attribute,
            descriptor.into_raw().cast::<Header>(),
        );
    }
}

/// **`function.__code__`／`__globals__` 的类属性换成真正的描述符实例**（task-8／缺口4）。
///
/// 为什么必须换：`Lib/types.py:63-64` 的
/// `GetSetDescriptorType = type(FunctionType.__code__)` 与
/// `MemberDescriptorType = type(FunctionType.__globals__)` 原先取到的是**原生函数**
/// （`builtin_function_or_method`）✗ ⇒ `types` 的两个别名都错 ✗ ⇒ 上游 `inspect._shadowed_dict`
/// 的 `type(class_dict) is types.GetSetDescriptorType` 永假 ⇒ `_check_class` 恒返回 sentinel
/// ⇒ `inspect.getattr_static` 恒 MISSING ✗。
///
/// 换成 `getset_descriptor`／`member_descriptor` 实例（**与 `type.__dict__['__dict__']` 同类型** ✓）
/// 后：`type(FunctionType.__code__).__name__ == "getset_descriptor"`、
/// `type(FunctionType.__globals__).__name__ == "member_descriptor"`（与参照 3.14.4 实测一致 ✓）。
///
/// **实例属性语义不变**：`f.__code__`／`f.__globals__` 仍走 `function` 的 `getattr` 槽
/// （[`crate::builtin::function::function_getattr`]）——类型字典这几项只在**类级取用**与
/// `type(...)` 上可见 ✓；`.__get__` 走 [`getset_descriptor_get`](crate::builtin_objects::getset_descriptor_get)
/// 的 `code`／`globals` 分派，与实例读**同一处真相** ✓。
pub(crate) fn install_function_dunder_descriptors(instance: &Instance) {
    let Some(function_type) = instance.hot_type(HotId::Function) else {
        return;
    };
    let Some(getset_type) = instance.hot_type(HotId::GetSetDescriptor) else {
        return;
    };
    let Some(member_type) = instance.hot_type(HotId::MemberDescriptor) else {
        return;
    };
    for (python_name, kind, descriptor_type) in [
        ("__code__", "code", getset_type),
        ("__globals__", "globals", member_type),
    ] {
        // **幂等**：已经是本类型字典自己的、且类型正确的描述符 ⇒ 不重装 ✓。
        let already = instance
            .type_lookup_owner(function_type, python_name)
            .is_some_and(|(owner, value)| {
                owner == function_type && instance.type_of(value) == descriptor_type
            });
        if already {
            continue;
        }
        let descriptor = instance.descriptor_instance(
            descriptor_type,
            kind,
            python_name,
            Some(function_type.cast::<crate::TypeObject>()),
            &[],
        );
        if let Some(previous) = instance.set_type_attribute(function_type, python_name, descriptor) {
            // SAFETY: `set_type_attribute` 交回的是被顶下来的旧值那份引用。
            unsafe { instance.release_object(previous.as_ptr()) };
        }
    }
}

/// **property 的数据描述符面**：`__set__`／`__delete__`（`__get__` 若 stdlib 已装则不重复 ✓）。
pub(crate) fn install_property_descriptors(instance: &Instance) {
    let Some(property_type) = instance.hot_type(HotId::Property) else {
        return;
    };
    install_type_method(
        instance,
        property_type,
        "__get__",
        crate::builtin::property::property_descriptor_get as crate::NativeFn,
    );
    install_type_method(
        instance,
        property_type,
        "__set__",
        crate::builtin::property::property_descriptor_set as crate::NativeFn,
    );
    install_type_method(
        instance,
        property_type,
        "__delete__",
        crate::builtin::property::property_descriptor_delete as crate::NativeFn,
    );
}

/// **staticmethod／classmethod 的 `__get__`**（`Lib/abc.py` 的
/// `class abstractclassmethod(classmethod)` 靠 classmethod 的类型字典项经 MRO 继承 ✓）。
pub(crate) fn install_static_and_classmethod_descriptors(instance: &Instance) {
    if let Some(ty) = instance.hot_type(HotId::StaticMethod) {
        install_type_method(
            instance,
            ty,
            "__get__",
            crate::builtin_objects::staticmethod_descriptor_get as crate::NativeFn,
        );
    }
    if let Some(ty) = instance.hot_type(HotId::ClassMethod) {
        // **补齐基类**（`P3-17` 顺带修的真缺口 ✓）：`classmethod` 类型在引导期是
        // `alloc_type_raw` 建的，**漏了** `register_bases` ✗ ⇒ MRO 为空 ⇒
        // `type_lookup(classmethod, "__get__")` 连**自己**的命名空间都看不到 ✗
        //（参照里 `classmethod` 继承 `object` ✓；`staticmethod`／`property` 都注册了基类 ✓）。
        // 修复放在**本安装器**里（不动引导期代码 ✓）：只在 MRO 为空时补一次 ✓，幂等 ✓。
        let mro_is_empty = unsafe { ty.as_ref() }.mro().is_empty();
        if mro_is_empty {
            if let Some(object_type) = instance.hot_type(HotId::Object) {
                instance.register_bases(ty, vec![object_type]);
            }
        }
        install_type_method(
            instance,
            ty,
            "__get__",
            crate::builtin_objects::classmethod_descriptor_get as crate::NativeFn,
        );
    }
}

/// **`P3-17` 同族 ＋ `functools.wraps.__name__` 正路的幂等安装器**（每个 `Instance` 各装一次 ✓）。
///
/// 调用点：`pyawa-stdlib` 的 `builtins_module::build`（`OM-15`：类型表按实例存放 ✓，
/// 所以**不能**做成进程级一次性 ✓）。
pub fn install_builtin_descriptors(instance: &Instance) {
    install_function_attribute_descriptors(instance);
    install_function_dunder_descriptors(instance);
    install_property_descriptors(instance);
    install_static_and_classmethod_descriptors(instance);
}
