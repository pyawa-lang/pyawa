// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **JIT 自调用直接路径**：调用方已确认是当前函数自调用，直接用快速帧路径并交给 runner，
/// 不经过 `call_for_jit`/`call_callable`/`DeferredScriptCall`/`execute_stack`。
///
/// 只接受无默认值、无闭包、精确位置参数、非生成器的普通函数；形状不符返回 `None`，
/// 调用方走原来的通用路径（此时没有任何调用发生，安全）。
pub fn call_function_direct<'a>(
    instance: &'a Instance,
    function: NonNull<Header>,
    args: &[crate::Value<'a>],
    runner: crate::JitEntryFn,
) -> Result<Option<crate::Value<'a>>, ExecError> {
    // SAFETY: JIT 自调用检测保证 function 是存活函数对象。
    let function_object = unsafe { &*function.as_ptr().cast::<FunctionObject>() };
    let code_header = function_object.code();
    // SAFETY: 函数对象持有 code 引用。
    let code = unsafe { &*code_header.as_ptr().cast::<CodeObject>() };
    let positional = args.len();
    if !function_object.defaults().is_empty()
        || function_object.kwdefaults().is_some()
        || !function_object.closure_slice().is_empty()
        || code.has_varargs()
        || code.has_varkeywords()
        || code.kwonlyargcount() != 0
        || positional != code.argcount()
        || code.nlocals() < code.argcount()
        || code.flags() & 0x2a0 != 0
    {
        return Ok(None);
    }

    let mut locals = code.take_frame_locals(code.nlocals());
    for (index, value) in args.iter().enumerate() {
        let raw = match value {
            crate::Value::None => instance.retain(instance.singletons().none()),
            crate::Value::Bool(flag) => instance.retain(instance.singletons().boolean(*flag)),
            crate::Value::Int(number) => instance.retain(
                instance
                    .singletons()
                    .small_int(*number)
                    .expect("Value::Int 一定在小整数表内"),
            ),
            crate::Value::Object(reference) => instance.retain(reference.as_ptr()),
        };
        locals[index] = Some(raw);
    }
    let frame = instance.alloc_frame_reinit(code_header, locals);
    if let Some(mapping) = function_object.globals() {
        // SAFETY: 映射由函数对象持有。
        unsafe { instance.incref_object(mapping.as_ptr()) };
        frame.get().set_globals(mapping);
    }
    if instance.enter_call().is_err() {
        return Err(instance.raise_builtin_error(
            "RecursionError",
            "maximum recursion depth exceeded",
        ));
    }
    let previous_function = instance.current_function();
    let held_function = instance.retain(function);
    instance.set_current_function(Some(held_function));
    let outcome = match execute_with_jit_runner(instance, &frame, runner) {
        Ok(Some(value)) => Ok(ExecOutcome::Returned(value)),
        Ok(None) => execute(instance, &frame),
        Err(error) => Err(error),
    };
    instance.set_current_function(previous_function);
    // SAFETY: held_function 是本次 retain 的引用。
    unsafe { instance.release_object(held_function.as_ptr()) };
    instance.leave_call();
    match outcome {
        Ok(ExecOutcome::Returned(value)) => Ok(Some(value)),
        Ok(ExecOutcome::Yielded(_)) => Err(ExecError::Unsupported {
            opcode: 0,
            what: "非生成器函数不该让出（码元被改坏了？）",
        }),
        Err(ExecError::Raised { exception }) => {
            crate::executor::runtime::attach_traceback(instance, exception.get());
            Err(ExecError::Raised { exception })
        }
        Err(other) => Err(other),
    }
}

// 极简体分类用到的码元（数值以 `opcode_metadata` 表为准）。
pub(crate) const RESUME: u8 = 128;
pub(crate) const LOAD_FAST_BORROW: u8 = 86;
pub(crate) const LOAD_FAST_BORROW_LOAD_FAST_BORROW: u8 = 87;
pub(crate) const LOAD_ATTR: u8 = 80;
pub(crate) const STORE_ATTR: u8 = 110;
pub(crate) const LOAD_CONST: u8 = 82;
pub(crate) const LOAD_GLOBAL: u8 = 92;
pub(crate) const LOAD_SMALL_INT: u8 = 94;
pub(crate) const BINARY_OP: u8 = 44;
pub(crate) const STORE_GLOBAL: u8 = 115;
pub(crate) const RETURN_VALUE: u8 = 35;

/// 极简体最多 7 条指令（`GlobalAdd1`）；再多就肯定不是极简体。
pub(crate) const INLINE_BODY_MAX_STEPS: usize = 8;

/// B：把整段字节码解成 `(opcode, oparg)` 序列；解码失败或超长一律 `None`。
///
/// 归属：极简体判定**只认整段**——曾经只比对头尾，`def m(self, p): self.f = p;
/// self.g = 'x'` 就被当成 `AttrSet` 内联，后半截语句**静默不执行**
/// （实测 `asyncio` 的 `SubprocessStreamProtocol.connection_made` 被吞 ⇒ Windows
/// 子进程 `proc.stdout` 恒为 `None`）。
pub(crate) fn decoded_inline_body(code: &CodeObject) -> Option<Vec<(u8, u32)>> {
    let mut decoder = crate::decode::Decoder::new(code.code());
    let mut steps = Vec::with_capacity(INLINE_BODY_MAX_STEPS);
    loop {
        // 解码失败（`DecodeError` 只带偏移、无引用载荷）等价于"不是极简体"，不是丢弃结果。
        match decoder.next_instruction().ok()? {
            Some(instruction) => {
                if steps.len() == INLINE_BODY_MAX_STEPS {
                    return None;
                }
                steps.push((instruction.opcode, instruction.oparg));
            }
            None => return Some(steps),
        }
    }
}

/// B：极简体识别口径（结果进 [`crate::code::InlineBody`]）：**整段**逐条一模一样才算。
///
/// 三条极简体的完整指令序列（实测 pyawa 编译产物）：
/// - `return self.attr`：`RESUME LOAD_FAST_BORROW 0 LOAD_ATTR 0 RETURN_VALUE`
/// - `self.attr = arg0`：`RESUME LOAD_FAST_BORROW_LOAD_FAST_BORROW 16 STORE_ATTR 0
///   LOAD_CONST None RETURN_VALUE`（`16` ＝ 先压值槽 1、再压对象槽 0）
/// - `g = g + 1; return g`：`RESUME LOAD_GLOBAL 0 LOAD_SMALL_INT 1 BINARY_OP 0
///   STORE_GLOBAL 0 LOAD_GLOBAL 0 RETURN_VALUE`
pub(crate) fn detect_inline_body(instance: &Instance, code: &CodeObject) -> crate::code::InlineBody {
    use crate::code::InlineBody;
    let Some(steps) = decoded_inline_body(code) else {
        return InlineBody::None;
    };
    if code.argcount() == 1
        && steps.as_slice()
            == [
                (RESUME, 0),
                (LOAD_FAST_BORROW, 0),
                (LOAD_ATTR, 0),
                (RETURN_VALUE, 0),
            ]
    {
        return InlineBody::AttrGet { name_index: 0 };
    }
    // `self.attr = arg0`：末条 `LOAD_CONST` 必须是 `None`，否则 `return 5` 之类会被
    // 当成"设完属性返回 `None`"而丢掉返回值。
    if code.argcount() == 2
        && steps.len() == 5
        && steps[0] == (RESUME, 0)
        && steps[1] == (LOAD_FAST_BORROW_LOAD_FAST_BORROW, 16)
        && steps[2] == (STORE_ATTR, 0)
        && steps[3].0 == LOAD_CONST
        && code.constant(steps[3].1 as usize) == Some(instance.singletons().none())
        && steps[4] == (RETURN_VALUE, 0)
    {
        return InlineBody::AttrSet { name_index: 0 };
    }
    if code.argcount() == 0
        && steps.as_slice()
            == [
                (RESUME, 0),
                (LOAD_GLOBAL, 0),
                (LOAD_SMALL_INT, 1),
                (BINARY_OP, 0),
                (STORE_GLOBAL, 0),
                (LOAD_GLOBAL, 0),
                (RETURN_VALUE, 0),
            ]
    {
        return InlineBody::GlobalAdd1 { name_index: 0 };
    }
    InlineBody::None
}

/// B：对 code 做一次极简体分类并缓存；后续 CALL／融合路径 O(1) 读取。
pub(crate) fn classify_inline_body(
    instance: &Instance,
    code: &CodeObject,
) -> crate::code::InlineBody {
    use crate::code::InlineBody;
    match code.inline_body() {
        InlineBody::Unknown => {}
        cached => return cached,
    }
    let classified = detect_inline_body(instance, code);
    code.set_inline_body(classified);
    classified
}

/// B Phase3：识别 `return self.attr`／`self.attr = v; return` 的极简方法体并内联，避免建帧。
pub(crate) fn try_inline_attr_method(
    instance: &Instance,
    code: &CodeObject,
    bound_self: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
) -> Option<Result<NonNull<Header>, ExecError>> {
    use crate::code::InlineBody;
    let Some(self_object) = bound_self else {
        return None;
    };
    match classify_inline_body(instance, code) {
        InlineBody::AttrGet { name_index } if args.is_empty() => {
            let attr_name = code.name_at(name_index as usize)?;
            if let Some(mapping) = crate::executor::protocol::instance_attributes(instance, self_object) {
                if let Some(value) = instance.dict_get(mapping, attr_name) {
                    unsafe { instance.incref_object(value.as_ptr()) };
                    return Some(Ok(value));
                }
            }
            Some(crate::executor::attribute_read(instance, self_object, attr_name))
        }
        InlineBody::AttrSet { name_index } if args.len() == 1 => {
            let attr_name = code.name_at(name_index as usize)?;
            let value = args[0];
            if let Some(mapping) = crate::executor::protocol::instance_attributes(instance, self_object) {
                instance.dict_set(mapping, attr_name, value);
                let none = instance.singletons().none();
                unsafe { instance.incref_object(none.as_ptr()) };
                return Some(Ok(none));
            }
            Some(
                match crate::executor::attribute_write(instance, self_object, attr_name, value) {
                    Ok(()) => {
                        let none = instance.singletons().none();
                        unsafe { instance.incref_object(none.as_ptr()) };
                        Ok(none)
                    }
                    Err(error) => Err(error),
                },
            )
        }
        _ => None,
    }
}

/// B Phase3：内联 `g = g + 1; return g`（全局小整数自增）——普通调用 global 档热路径。
pub(crate) fn try_inline_global_add1(
    instance: &Instance,
    code: &CodeObject,
    function_globals: Option<NonNull<Header>>,
    bound_self: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
) -> Option<Result<NonNull<Header>, ExecError>> {
    use crate::code::InlineBody;
    if bound_self.is_some() || !args.is_empty() {
        return None;
    }
    let InlineBody::GlobalAdd1 { name_index } = classify_inline_body(instance, code) else {
        return None;
    };
    let globals = function_globals?;
    let name = code.name_at(name_index as usize)?;
    let Some(current) = instance.dict_get(globals, name) else {
        return Some(Err(instance.raise_builtin_error(
            "NameError",
            &format!("name '{name}' is not defined"),
        )));
    };
    let Some(value) = instance.int_value(current) else {
        return None;
    };
    let Some(next) = value.checked_add(1) else {
        return None;
    };
    let result = if let Some(tag) = crate::TaggedValue::try_small_int(next) {
        tag.into_owned_ptr(instance)
    } else {
        instance.new_int(next)
    };
    // dict_set 借用并另 incref；本函数把 `result` 那份所有权交给调用方。
    instance.dict_set(globals, name, result);
    Some(Ok(result))
}

/// B：供融合路径使用——对函数对象做 AttrGet／AttrSet／GlobalAdd1 直办。
pub(crate) fn try_simple_function_body(
    instance: &Instance,
    function: NonNull<Header>,
    bound_self: Option<NonNull<Header>>,
    arg0: Option<NonNull<Header>>,
) -> Option<Result<NonNull<Header>, ExecError>> {
    use crate::code::InlineBody;
    if unsafe { function.as_ref() }.ty() != instance.hot_type(HotId::Function).expect("function") {
        return None;
    }
    let function_object = unsafe { &*function.as_ptr().cast::<FunctionObject>() };
    if !function_object.defaults().is_empty()
        || function_object.kwdefaults().is_some()
        || !function_object.closure_slice().is_empty()
    {
        return None;
    }
    let code = unsafe { &*function_object.code().as_ptr().cast::<CodeObject>() };
    if code.flags() & 0x2a0 != 0 {
        return None;
    }
    match classify_inline_body(instance, code) {
        InlineBody::AttrGet { .. } => {
            let args: &[NonNull<Header>] = &[];
            try_inline_attr_method(instance, code, bound_self, args)
        }
        InlineBody::AttrSet { .. } => {
            let arg = arg0?;
            try_inline_attr_method(instance, code, bound_self, &[arg])
        }
        InlineBody::GlobalAdd1 { .. } => {
            try_inline_global_add1(instance, code, function_object.globals(), bound_self, &[])
        }
        _ => None,
    }
}

/// **沿 MRO 继承来的 `call` 槽**（task-7）——**一处口径**：`call_callable` 的实例调用回退与
/// [`Instance::is_callable`] 共用本函数 ⇒ "调用"与"`callable()`"不漂 ✓。
///
/// 语义：参照的 `tp_call` 在**建子类时从基类继承** ✓ ⇒ 实例的**精确类型**没有 `call` 槽时，
/// 沿 `mro()`（`mro[0]` 是自己，已由调用方查过 ✓）找**第一个带 `call` 槽的基类** ✓。
///
/// **载荷必须同构**（`instance_size` 相同）才会返回槽 ✓：`CallFn` 按**基类的载荷**强转实例
/// （`weakref_call` 读 `WeakRefObject.target` ✓）⇒ 布局不同的子类若走上基类槽，读到的是别人的
/// 字段（实测：`class KeyedRef(weakref.ref)` 未继承载荷时强调 ⇒ `null pointer dereference` abort ✗）。
/// 所以这把"谁能继承谁的槽"与 `classes.rs` 的"内建布局族"口径绑在一起 ✓ —— 布局没继承 ⇒
/// 明确回 `None`、照旧报"不可调用" ✓，绝不冒险强转 ✓。
pub(crate) fn inherited_call_slot(
    ty: NonNull<TypeObject>,
) -> Option<crate::type_object::CallFn> {
    // SAFETY: 调用方保证 `ty` 是存活对象的类型（注册表持有 ✓）。
    let info = unsafe { ty.as_ref() };
    let instance_size = info.instance_size();
    for base in info.mro().into_iter().skip(1) {
        // SAFETY: base 由注册表持有。
        let base_info = unsafe { base.as_ref() };
        let Some(slot) = base_info.slots().call else {
            continue;
        };
        if base_info.instance_size() != instance_size {
            continue;
        }
        return Some(slot);
    }
    None
}
