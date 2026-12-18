use crate::HotId;
use crate::executor::{attribute::attribute_lookup_swallowing, attribute_lookup, bind_arguments, builtin_type, execute, execute_with_jit_runner, own_code, raise_builtin, release, value_into_raw};
use crate::executor::Attribute;
use crate::builtin_objects::BuiltinFunctionObject;
use core::cell::Cell;
use crate::code::CodeObject;
use crate::executor::ExecError;
use crate::executor::ExecOutcome;
use crate::frame::Frame;
use crate::frame::CallCompletion as FrameCallCompletion;
use crate::frame::TextProtocol;
use crate::builtin_objects::FunctionObject;
use crate::builtin_objects::GeneratorObject;
use crate::header::Header;
use crate::instance::Instance;
use crate::builtin_objects::MethodObject;
use core::ptr::NonNull;
use crate::type_object::TypeObject;


/// **调用类创建钩子 `__init_subclass__`** ✓（第 722 轮真 bug 修 ✗；task-24 尾件扩关键字 ✓）。
///
/// 参照的语义是**隐式类方法** ✓：`type.__new__` 取的是 `getattr(super(new, new),
/// "__init_subclass__")` 这个**绑定类方法** ✓ ⇒ `cls` ＝ **新子类** ✓、**不另加位置实参** ✓。
/// 先前走 [`call_dunder_method`] ✗：它把**基类**当 `this`、又把新类当**位置实参** ✗ ⇒
/// `def __init_subclass__(cls, /, **kwargs)` 报
/// `TypeError: __init_subclass__() takes 1 positional argument but 2 were given` ✗
/// —— `Lib/random.py:225` 正是这个签名 ⇒ `import random` 直接失败 ✓；这是**通用**缺口（不止 random ✓）。
///
/// **类关键字要原样转交** ✓（task-24 尾件 ✓）：`class X(_Final, _NotIterable, _root=True)` 的
/// `_root=True` 要落到 `_Final.__init_subclass__(cls, /, *args, **kwds)` 的 `**kwds` ✓
/// （`Lib/typing.py:498` ✓ —— 先前不转交 ⇒ `'_root' not in kwds` ⇒ `Cannot subclass special typing classes` ✗）。
/// 解析口径照参照：**经新类的 MRO 找一次、且跳过新类自己** ✓（`super(new, new).__init_subclass__` ✓
/// —— 否则类**自己**定义的 `__init_subclass__` 会在建它自己时被调用 ✗，实测 `Lib/functools.py:273`
/// 的 `_PlaceholderType.__init_subclass__` 就是这么冒出来的 `TypeError` ✓）。
pub(crate) fn call_init_subclass(
    instance: &Instance,
    new_class: NonNull<Header>,
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<(), ExecError> {
    // SAFETY: new_class 是刚建出的类型对象（头部在首位 ✓）。
    let mro = unsafe { new_class.cast::<crate::TypeObject>().as_ref() }
        .mro()
        .to_vec();
    // **跳过新类自己**（`mro[0]` ✓），找 MRO 上**自己命名空间里**有 `__init_subclass__` 的第一个基类 ✓；
    // 直接用命名空间里那一项（**不走属性通道** ✗ —— 那会把 `classmethod` 绑到**基类**上 ✗，
    // 参照绑的是**新类** ✓：实测 `class Protocol(Generic)` 的 `cls.__name__` 必须是 `Protocol` ✓）。
    let mut entry: Option<NonNull<Header>> = None;
    for base in mro.iter().skip(1) {
        let Some(namespace) = instance.type_namespace(base.cast::<Header>()) else {
            continue;
        };
        if let Some(found) = instance.dict_get(namespace, "__init_subclass__") {
            entry = Some(found);
            break;
        }
    }
    let Some(entry) = entry else {
        return Ok(());
    };
    // `__init_subclass__` 是**隐式类方法** ✓：显式 `classmethod(...)` 形态要拆出内层函数 ✓
    //（`Generic.__init_subclass__ = classmethod(_generic_init_subclass)` ✓ `Lib/typing.py:2131` ✓）。
    let callable = if Some(unsafe { entry.as_ref() }.ty()) == instance.hot_type(HotId::ClassMethod) {
        // SAFETY: 类型身份刚确认。
        unsafe { &*entry.as_ptr().cast::<crate::builtin_objects::ClassMethodObject>() }.function()
    } else {
        entry
    };
    // **`call_callable` 接管实参引用** ✓（它调用完会逐项 `release` ✓）⇒ 交进去的每项都得是**自己那份** ✓
    // —— `kwargs` 是调用方的**借用视图** ✗（先前直接 `to_vec()` ⇒ 与调用方各释放一次 ⇒ **双重释放** ✗：
    // 实测 `class A(F, x=True)` 之后同一关键字名表常量的字符串被释放 ⇒ 第二个同类类拿到悬垂键 ✗）。
    let owned: Vec<(NonNull<Header>, NonNull<Header>)> = kwargs
        .iter()
        .map(|(key, value)| (instance.retain(*key), instance.retain(*value)))
        .collect();
    // `cls` ＝ **新类** ✓（不另加位置实参 ✓）。
    let result = call_callable(instance, callable, Some(new_class), Vec::new(), owned, 0)?;
    release(instance, result);
    Ok(())
}

/// 按**属性通道**（`TS-44`）在对象上找一个 dunder 并调用它（找不到就什么也不做）。
///
/// 用于类创建钩子（`__init_subclass__`）一类"有就调、没有就算了"的钩子。
pub(crate) fn call_dunder_method(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
    args: &[NonNull<Header>],
) -> Result<(), ExecError> {
    let found = match attribute_lookup(instance, object, name) {
        Ok(found) => found,
        Err(error) => {
            // **探针丢异常要引用**（round 198 真泄漏修 ✗）。
            crate::executor::runtime::discard_error(instance, &error);
            return Ok(());
        }
    };
    let (callable, this) = match found {
        Attribute::Method { function, this } => (function, this),
        Attribute::Value(method) | Attribute::Owned(method) => (method, object),
    };
    let mut call_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len());
    for argument in args {
        // SAFETY: 调用方保证实参存活。
        unsafe { instance.incref_object(argument.as_ptr()) };
        call_args.push(*argument);
    }
    let result = call_callable(instance, callable, Some(this), call_args, Vec::new(), 0)?;
    release(instance, result);
    Ok(())
}

/// 按值调用一个可调用对象（`AB-24` 的宿主交接面与 `pa_call` 用）。
///
/// 实参是**借用视图**；成功返回**新引用**。异常经 [`ExecError::Raised`] 上抛。
pub fn call_value(
    instance: &Instance,
    callable: NonNull<Header>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    // **内建可调用的快路**（round 174）：`call_value` 内部调用点极多（属性探针／迭代协议／
    // `call_object_method`…）⇒ 先前每次都把**借用实参**逐份 incref 进 `Vec` 再交给
    // `call_callable`（后者再逐份释放）✗ ⇒ 两次分配 ＋ 每实参两次原子无关计数。内建函数
    // （`builtin_function_or_method`）的 `NativeFn` 契约本来就是"实参借用视图"，可直接调用 ✓。
    if kwargs.is_empty() {
        // SAFETY: callable 由调用方保证存活。
        let callable_type = unsafe { callable.as_ref() }.ty();
        if callable_type == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记") {
            // SAFETY: 类型身份刚确认。
            let native = unsafe { &*callable.as_ptr().cast::<BuiltinFunctionObject>() };
            let function = native.function();
            // **调用边类型化**（B3 试点，round 252）：实参是 `Borrowed` 借用视图、返回值是
            // `NewRef` 新引用；canary（`PYAWA_REFCOUNT_CANARY=1`）在边界上核对
            // "入参计数不下降／返回值活着"（`OM-16`／`OM-19`／`AB-15`／`AB-16`）。
            // SAFETY: `NativeFn` 契约＝借用视图 ＋ 新引用返回值（本轮试点只覆盖这一条快路 ✓）。
            let result = unsafe {
                crate::call_edge::call_builtin_borrowed(instance, native.name(), function, args, kwargs)
            }?;
            return Ok(result.into_raw());
        }
    }
    let mut owned_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len());
    for argument in args {
        // SAFETY: 调用方保证实参存活。
        unsafe { instance.incref_object(argument.as_ptr()) };
        owned_args.push(*argument);
    }
    let mut owned_kwargs: Vec<(NonNull<Header>, NonNull<Header>)> = Vec::with_capacity(kwargs.len());
    for (key, value) in kwargs {
        // SAFETY: 同上。
        unsafe {
            instance.incref_object(key.as_ptr());
            instance.incref_object(value.as_ptr());
        }
        owned_kwargs.push((*key, *value));
    }
    call_callable(instance, callable, None, owned_args, owned_kwargs, 0)
}

/// 按**属性通道**在对象上找一个方法并调用（`TS-44`）：找不到返回 `Ok(None)`，
/// 找到就返回调用的结果（**新引用**）。
pub(crate) fn call_object_method(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
    args: &[NonNull<Header>],
) -> Result<Option<NonNull<Header>>, ExecError> {
    let found = match attribute_lookup(instance, object, name) {
        Ok(found) => found,
        Err(error) => {
            // **探针丢异常要引用**（round 198 真泄漏修 ✗）。
            crate::executor::runtime::discard_error(instance, &error);
            return Ok(None);
        }
    };
    let (callable, this) = match found {
        Attribute::Method { function, this } => (function, this),
        Attribute::Value(method) | Attribute::Owned(method) => (method, object),
    };
    let mut call_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len());
    for argument in args {
        // SAFETY: 调用方保证实参存活。
        unsafe { instance.incref_object(argument.as_ptr()) };
        call_args.push(*argument);
    }
    let result = call_callable(instance, callable, Some(this), call_args, Vec::new(), 0)?;
    Ok(Some(result))
}

/// 调用一个可调用对象（本片只有函数对象）。
/// 调用一个可调用对象（**新引用**返回值）。
///
/// **`bound_self` 的所有权契约**：它是**借用**——调用方持有那份引用，本函数不释放它。
/// 需要长期持有（进实参表、进生成的实例）的路径各自 `incref`。
/// **抽象类实例化拦截**（round 64）：`__abstractmethods__` 非空 ⇒ 参照的
/// `Can't instantiate abstract class … without an implementation for abstract method(s) '…'` ✓。
///
/// 参照在 `object.__new__` 里查类型标志；本层没有那个标志 ⇒ 直接在**类属性**
/// `__abstractmethods__` 上查（`ABCMeta` 在每个类创建时都算好、含继承来的抽象方法 ✓）。
/// 名字按**字典序**排（参照实测 `'a', 'b'` 有序 ✓）。
fn reject_abstract_instantiation(
    instance: &Instance,
    class: NonNull<crate::TypeObject>,
    class_name: &str,
) -> Result<(), ExecError> {
    let Some(value) = instance.attribute_optional_discarding(
        class.cast::<Header>(),
        "__abstractmethods__",
    ) else {
        return Ok(());
    };
    let items = match instance.iterable_items(value) {
        Ok(items) => items,
        Err(error) => {
            // SAFETY: value 是本函数持有的新引用。
            unsafe { instance.release_object(value.as_ptr()) };
            return Err(error);
        }
    };
    let mut names: Vec<String> = items
        .unwrap_or_default()
        .iter()
        .filter_map(|item| instance.text_of(*item).map(str::to_owned))
        .collect();
    // SAFETY: value 那份引用用完归还。
    unsafe { instance.release_object(value.as_ptr()) };
    if names.is_empty() {
        return Ok(());
    }
    names.sort();
    let quoted: Vec<String> = names.iter().map(|name| format!("'{name}'")).collect();
    let list = if quoted.len() == 1 {
        quoted[0].clone()
    } else {
        let head = quoted[..quoted.len() - 1].join(", ");
        let last = quoted.last().cloned().unwrap_or_default();
        format!("{head}, {last}")
    };
    let noun = if names.len() == 1 { "method" } else { "methods" };
    let message = format!(
        "Can't instantiate abstract class {class_name} without an implementation for abstract {noun} {list}"
    );
    Err(raise_builtin(instance, "TypeError", &message))
}

/// **A-4 P2**：`CALL` 完成模式的 RAII 守卫——未被消费时（内层调用不是脚本帧，例如
/// `__init__` 是原生槽）把 `Override` 那份引用归还并清位。
struct CallCompletionGuard<'a> {
    instance: &'a Instance,
    frame: &'a Frame,
}

impl<'a> CallCompletionGuard<'a> {
    fn install(instance: &'a Instance, mode: FrameCallCompletion) -> Option<Self> {
        let caller = instance.current_frame()?;
        // SAFETY: `current_frame` 是正在执行本调用的帧，帧存活；本守卫只在同一调用栈层内使用。
        let frame = unsafe { &*caller.as_ptr().cast::<Frame>() };
        frame.set_call_completion(mode);
        Some(Self { instance, frame })
    }
}

impl Drop for CallCompletionGuard<'_> {
    fn drop(&mut self) {
        if let Some(mode) = self.frame.take_call_completion() {
            match mode {
                FrameCallCompletion::Override(value) | FrameCallCompletion::NextDefault(value) => {
                    // SAFETY: 这份引用由完成模式持有，未被消费 ⇒ 归还。
                    unsafe { self.instance.release_object(value.as_ptr()) };
                }
                FrameCallCompletion::Result | FrameCallCompletion::Text(_) | FrameCallCompletion::NativeChild => {}
            }
        }
    }
}

/// **A-4 P4**：`repr(obj)`／`str(obj)` 要调用的用户文本 dunder（脚本函数才挂起）。
///
/// 返回 `(function, this, 实际调用的 dunder 名)`：
/// - `__repr__`：类型（含用户基类）上自己的 `__repr__`，且是脚本函数；
/// - `__str__`：自己的脚本 `__str__`；没有则回退到脚本 `__repr__`（`object.__str__` 的默认语义）。
///   **错误标签仍按请求的协议**（`str()` 的回退失败报 `__str__ returned non-string`，参照口径）。
pub(crate) fn text_dunder(
    instance: &Instance,
    object: NonNull<Header>,
    protocol: &'static str,
) -> Option<(NonNull<Header>, Option<NonNull<Header>>, &'static str)> {
    if instance.is_type_object(object) || instance.has_host_object_ops(object) {
        return None;
    }
    let ty = instance.type_of(object);
    // (是否存在"自己的"实现, 若是脚本函数则给出 `(函数, 是否 staticmethod)`)
    let lookup = |name: &str| -> (bool, Option<(NonNull<Header>, bool)>) {
        let Some((owner, found)) = instance.type_lookup_owner(ty, name) else {
            return (false, None);
        };
        if Some(owner) == instance.hot_type(HotId::Object) {
            return (false, None);
        }
        let found_type = instance.type_of(found);
        if instance.type_name(found_type) == "function" {
            return (true, Some((found, false)));
        }
        if instance.type_name(found_type) == "staticmethod" {
            // SAFETY: 类型身份刚确认。
            let inner = unsafe {
                &*found.as_ptr().cast::<crate::builtin_objects::StaticMethodObject>()
            }
            .function();
            if instance.type_name(instance.type_of(inner)) == "function" {
                return (true, Some((inner, true)));
            }
        }
        // 有自己的实现、但不是脚本函数（例如 `StrEnum.__str__ = str.__str__` 的原生槽）
        // ⇒ **交给原生路径**，不能误回退到 `__repr__`。
        (true, None)
    };
    if protocol == "__repr__" {
        let (_, found) = lookup("__repr__");
        return found.map(|(found, is_static)| {
            let this = if is_static { None } else { Some(object) };
            (found, this, "__repr__")
        });
    }
    let (has_str, str_found) = lookup("__str__");
    if let Some((found, is_static)) = str_found {
        let this = if is_static { None } else { Some(object) };
        return Some((found, this, "__str__"));
    }
    if has_str {
        // 自己的 `__str__` 是原生实现 ⇒ 原生路径（如 `StrEnum`）。
        return None;
    }
    let (_, repr_found) = lookup("__repr__");
    repr_found.map(|(found, is_static)| {
        let this = if is_static { None } else { Some(object) };
        (found, this, "__repr__")
    })
}

/// **A-4 P5b-2a**：任意名字的**实例脚本方法**（只接非 static 的 `function`；
/// reflected／子类优先级等交给调用方回退，P5b-2b）。
pub(crate) fn script_instance_method(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
) -> Option<(NonNull<Header>, NonNull<Header>)> {
    if instance.is_type_object(object) || instance.has_host_object_ops(object) {
        return None;
    }
    let ty = instance.type_of(object);
    let (owner, found) = instance.type_lookup_owner(ty, name)?;
    if Some(owner) == instance.hot_type(HotId::Object) {
        return None;
    }
    if instance.type_name(instance.type_of(found)) == "function" {
        Some((found, object))
    } else {
        None
    }
}

/// **A-4 P4b-2**：元素用户 `__repr__` 的脚本入口（A-1 worklist 挂起判据）。
pub(crate) fn repr_script_dunder(
    instance: &Instance,
    object: NonNull<Header>,
) -> Option<(NonNull<Header>, Option<NonNull<Header>>)> {
    text_dunder(instance, object, "__repr__").map(|(function, this, _)| (function, this))
}

/// **A-4 P4b-2**：容器 `repr`/`str` 的 CALL 期间置位"允许 worklist 挂起"的 RAII 守卫；
/// 任何返回路径（含挂起错误）都会清位（worklist 自己消费时也会提前清）。
struct ReprArmGuard<'a> {
    frame: &'a Frame,
}

impl Drop for ReprArmGuard<'_> {
    fn drop(&mut self) {
        self.frame.set_native_plan_armed(false);
    }
}

/// **A-4 P4**：挂起一次文本 dunder 调用（`repr`／`str` 完成模式）。
///
/// 所有权：**接手** `args`／`kwargs`（原调用实参）；返回 `Err(DeferredScriptCall)` 时它们已
/// 归还。子帧返回后由驱动校验"必须是 str"并压结果。
fn suspend_text_call(
    instance: &Instance,
    dunder: NonNull<Header>,
    this: Option<NonNull<Header>>,
    _dunder_name: &'static str,
    protocol_label: &'static str,
    args: Vec<NonNull<Header>>,
    kwargs: Vec<(NonNull<Header>, NonNull<Header>)>,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    let protocol = if protocol_label == "__repr__" {
        TextProtocol::Repr
    } else {
        TextProtocol::Str
    };
    let _completion = CallCompletionGuard::install(
        instance,
        FrameCallCompletion::Text(protocol),
    );
    let result = call_callable(instance, dunder, this, Vec::new(), Vec::new(), opcode);
    // 原调用的实参由本函数接手（文本 dunder 不吃它们）。
    for argument in args {
        release(instance, argument);
    }
    for (key, value) in kwargs {
        release(instance, key);
        release(instance, value);
    }
    match result {
        Ok(value) => {
            // 防御：dunder 若是生成器函数，会**不跑函数体**直接给出生成器对象 ⇒ 这里按参照报错。
            // SAFETY: value 是新引用，存活。
            let ty = unsafe { value.as_ref() }.ty();
            if !instance.is_subtype(ty, instance.singletons().str_type()) {
                // SAFETY: 类型名由注册表持有。
                let type_name = unsafe { ty.as_ref() }.name();
                // SAFETY: value 归本函数归还。
                unsafe { instance.release_object(value.as_ptr()) };
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("{protocol_label} returned non-string (type {type_name})"),
                ));
            }
            Ok(value)
        }
        Err(error) => Err(error),
    }
}

/// **A-4 P2**：当前帧的字节码 CALL 目标是否就是 `outer`（只有这种"外层 CALL 直接命中"
/// 才允许把内层脚本调用当作 CALL 的完成；嵌套在别的原生调用里的类构造仍走旧递归）。
fn outer_call_authorized(instance: &Instance, outer: NonNull<Header>) -> bool {
    instance.current_frame().is_some_and(|caller| {
        // SAFETY: `current_frame` 是正在执行的调用者帧，帧存活。
        let frame = unsafe { &*caller.as_ptr().cast::<Frame>() };
        frame.deferred_target() == Some(outer)
    })
}

/// **A-4 P3**：当前帧的字节码 CALL 目标是否就是内建 `next`（只有 `next(obj)`／
/// `next(obj, default)` 这种"外层 CALL 直接命中 next"才把用户 `__next__` 的脚本帧当 CALL 完成）。
pub(crate) fn outer_call_is_builtin_next(instance: &Instance) -> bool {
    let Some(caller) = instance.current_frame() else {
        return false;
    };
    // SAFETY: `current_frame` 是正在执行的调用者帧，帧存活。
    let frame = unsafe { &*caller.as_ptr().cast::<Frame>() };
    let Some(target) = frame.deferred_target() else {
        return false;
    };
    // SAFETY: target 是 CALL 的存活被调对象。
    let ty = unsafe { target.as_ref() }.ty();
    if ty != instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_fn 已登记") {
        return false;
    }
    // SAFETY: 类型身份刚确认 ⇒ `BuiltinFunctionObject` 载荷。
    unsafe { &*target.as_ptr().cast::<crate::builtin_objects::BuiltinFunctionObject>() }
        .name()
        == "next"
}

/// **A-4 P2**：调用 `__init__` 并校验"必须返回 `None`"。
///
/// 若外层字节码 CALL 的目标就是这个类，则把本次 `__init__` 的脚本帧交给驱动完成 CALL
/// （`CallCompletion::Override(created)`：子帧返回后压 `created`，忽略并校验其返回值）；
/// 否则保持原来的嵌套调用（`D1` 预算照旧）。
///
/// **所有权**：`created` 仍归调用方；`Override` 另新增一份引用，未消费时由守卫归还。
fn call_initializer(
    instance: &Instance,
    class: NonNull<crate::TypeObject>,
    created: NonNull<Header>,
    initializer: NonNull<Header>,
    init_args: Vec<NonNull<Header>>,
    kwargs: Vec<(NonNull<Header>, NonNull<Header>)>,
    opcode: u8,
) -> Result<(), ExecError> {
    // **只有 Python 级 `__init__`（脚本函数）**才做"必须返回 None"校验与挂起完成：
    // 本层原生 `__init__` 实现是"返回 self"的 Rust 约定（`io`／`csv`／`socket` 等），
    // 参照的 C 槽返回的是状态码而非对象 ⇒ 不能拿同一句 TypeError 误伤它们（P2 边界）。
    let script_initializer = instance.type_name(instance.type_of(initializer)) == "function";
    let _completion = if script_initializer && outer_call_authorized(instance, class.cast::<Header>())
    {
        // SAFETY: `created` 是新引用（调用方持有），这里再新增一份交给完成模式。
        unsafe { instance.incref_object(created.as_ptr()) };
        CallCompletionGuard::install(instance, FrameCallCompletion::Override(created))
    } else {
        None
    };
    match call_callable(instance, initializer, None, init_args, kwargs, opcode) {
        Ok(value) => {
            if script_initializer && value != instance.singletons().none() {
                let error = crate::executor::init_return_type_error(instance, value);
                // SAFETY: `value` 是本函数拥有的新引用。
                unsafe { instance.release_object(value.as_ptr()) };
                return Err(error);
            }
            // SAFETY: 同上。
            unsafe { instance.release_object(value.as_ptr()) };
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// **字节码 `CALL` 的入口**（`PLAN §12.22` S2）：在调用 `call_callable` 前把"延迟目标"置为
/// **本次被调对象**；`call_callable` 若真的到"要跑脚本函数体"那一步，就把准备好的帧交回
/// [`crate::execute`] 的驱动循环（脚本调用不吃原生栈）。
///
/// `args` 用切片：少参数 CALL 可由调用方放在栈上数组里，避免每层递归 `Vec` 堆分配。
/// 嵌套调用（类实例化里的 `__init__` 等）的目标不匹配 ⇒ 照旧递归执行（行为不变）。
pub(crate) fn call_from_bytecode(
    instance: &Instance,
    caller: &Frame,
    callable: NonNull<Header>,
    bound_self: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: Vec<(NonNull<Header>, NonNull<Header>)>,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    // **B Phase3**：极简体内联在置 deferred_target 之前完成（省挂起协议开销）。
    if kwargs.is_empty() {
        // SAFETY: callable 存活。
        let ty = unsafe { callable.as_ref() }.ty();
        if ty == instance.hot_type(HotId::Function).expect("function 已登记") {
            let function_object = unsafe { &*callable.as_ptr().cast::<FunctionObject>() };
            if function_object.defaults().is_empty()
                && function_object.kwdefaults().is_none()
                && function_object.closure_slice().is_empty()
            {
                let code = unsafe { &*function_object.code().as_ptr().cast::<CodeObject>() };
                if code.flags() & 0x2a0 == 0 {
                    if let Some(result) = try_inline_attr_method(instance, code, bound_self, args) {
                        for &argument in args {
                            release(instance, argument);
                        }
                        return result;
                    }
                    if let Some(result) = try_inline_global_add1(
                        instance,
                        code,
                        function_object.globals(),
                        bound_self,
                        args,
                    ) {
                        for &argument in args {
                            release(instance, argument);
                        }
                        return result;
                    }
                    // 普通精确位置参数函数：切片直填 locals，不经 `args.to_vec()`。
                    if let Some(result) = try_plain_function_deferred(
                        instance,
                        caller,
                        callable,
                        function_object,
                        code,
                        bound_self,
                        args,
                        opcode,
                    ) {
                        return result;
                    }
                }
            }
        }
    }
    // **P0 起按帧**（原为实例级单 Cell）：嵌套挂起/回调时不会互相串。
    caller.set_deferred_target(Some(callable));
    let result = call_callable(instance, callable, bound_self, args.to_vec(), kwargs, opcode);
    caller.set_deferred_target(None);
    result
}

/// 无默认／无闭包／无 kwargs／精确位置参数的脚本函数：切片绑 locals 后交驱动。
///
/// 命中则返回 `Some`；形状不符返回 `None`（调用方再走通用 `call_callable`）。
/// 语义对齐 `call_callable` 里「deferred_target 匹配 ⇒ DeferredScriptCall」分支。
fn try_plain_function_deferred(
    instance: &Instance,
    _caller: &Frame,
    callable: NonNull<Header>,
    function_object: &FunctionObject,
    code: &CodeObject,
    bound_self: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _opcode: u8,
) -> Option<Result<NonNull<Header>, ExecError>> {
    let positional = args.len() + usize::from(bound_self.is_some());
    if code.has_varargs()
        || code.has_varkeywords()
        || code.kwonlyargcount() != 0
        || positional != code.argcount()
        || code.nlocals() < code.argcount()
    {
        return None;
    }

    let mut locals = code.take_frame_locals(code.nlocals());
    let mut index = 0usize;
    if let Some(self_object) = bound_self {
        // SAFETY: 调用方持有借用；locals 要自己那份。
        unsafe { instance.incref_object(self_object.as_ptr()) };
        locals[index] = Some(self_object);
        index += 1;
    }
    for &value in args {
        locals[index] = Some(value);
        index += 1;
    }

    let code_header = function_object.code();
    let frame = instance.alloc_frame_reinit(code_header, locals);
    if let Some(mapping) = function_object.globals() {
        // SAFETY: 映射由函数持有。
        unsafe { instance.incref_object(mapping.as_ptr()) };
        frame.get().set_globals(mapping);
    }

    if instance.enter_call().is_err() {
        return Some(Err(instance.raise_builtin_error(
            "RecursionError",
            "maximum recursion depth exceeded",
        )));
    }

    // 挂起／completion 少见：先探当前帧；普通同步调用不碰 deferred_target Cell。
    if let Some(caller_header) = instance.current_frame() {
        // SAFETY: 当前执行帧存活。
        let current = unsafe { &*caller_header.as_ptr().cast::<Frame>() };
        if current.suspension_armed() {
            if let Some(value) = current.suspension_memo_hit(instance) {
                instance.leave_call();
                return Some(Ok(value));
            }
            current.arm_suspension(false);
            let raw = frame.as_ptr().cast::<Header>();
            core::mem::forget(frame);
            return Some(Err(ExecError::SuspendScriptCall { frame: raw }));
        }
        if let Some(mode) = current.take_call_completion() {
            let mut result_override = None;
            let mut next_default = None;
            let mut text_label = None;
            let mut native_child = false;
            match mode {
                FrameCallCompletion::Result => {}
                FrameCallCompletion::Override(value) => result_override = Some(value),
                FrameCallCompletion::NextDefault(value) => next_default = Some(value),
                FrameCallCompletion::Text(label) => text_label = Some(label),
                FrameCallCompletion::NativeChild => native_child = true,
            }
            instance.set_pending_function(Some(callable));
            let raw = frame.as_ptr().cast::<Header>();
            core::mem::forget(frame);
            return Some(Err(ExecError::DeferredScriptCall {
                frame: raw,
                result_override,
                next_default,
                text_label,
                native_child,
            }));
        }
    }

    // JIT 自调用：已经拿到快速帧，直接跑 runner，不再绕 DeferredScriptCall/execute_stack。
    if let Some(runner) = instance.take_jit_self_runner() {
        let previous_function = instance.current_function();
        let held_function = instance.retain(callable);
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
        return Some(match outcome {
            Ok(ExecOutcome::Returned(value)) => Ok(value_into_raw(instance, value)),
            Ok(ExecOutcome::Yielded(_)) => Err(ExecError::Unsupported {
                opcode: 0,
                what: "非生成器函数不该让出（码元被改坏了？）",
            }),
            Err(ExecError::Raised { exception }) => {
                crate::executor::runtime::attach_traceback(instance, exception.get());
                Err(ExecError::Raised { exception })
            }
            Err(other) => Err(other),
        });
    }
    instance.set_pending_function(Some(callable));
    let raw = frame.as_ptr().cast::<Header>();
    core::mem::forget(frame);
    Some(Err(ExecError::DeferredScriptCall {
        frame: raw,
        result_override: None,
        next_default: None,
        text_label: None,
        native_child: false,
    }))
}

include!("call.rs.comments.rs");

