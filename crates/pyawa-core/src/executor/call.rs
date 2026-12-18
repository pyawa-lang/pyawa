//! **`call` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `call_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：`attribute_lookup`、`bind_arguments`、`builtin_type`、`execute`、`function_closure`、`function_defaults`、`is_type_object`、`own_code`、`push`、`raise_builtin`、`release`、`value_into_raw` ✓；
//! * `use` 块照抄原文件 ✓（`cargo fix` 随后删多余的 ✓），缺失项由自愈循环补 ✓。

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

pub(crate) fn call_callable(
    instance: &Instance,
    callable: NonNull<Header>,
    bound_self: Option<NonNull<Header>>,
    args: Vec<NonNull<Header>>,
    kwargs: Vec<(NonNull<Header>, NonNull<Header>)>,
    opcode: u8,
) -> Result<NonNull<Header>, ExecError> {
    // SAFETY: callable 是帧值栈上的存活对象。
    let ty = unsafe { callable.as_ref() }.ty();
    // **W3b**：最高频内建 `len(精确容器)` 的直取快路（不碰通用协议/参数绑定）。
    if args.len() == 1
        && kwargs.is_empty()
        && bound_self.is_none()
        && ty == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_fn 已登记")
    {
        // SAFETY: 类型刚确认。
        let builtin = unsafe { &*callable.as_ptr().cast::<crate::BuiltinFunctionObject>() };
        if builtin.name() == "len" {
            let argument = args[0];
            let argument_type = instance.type_of(argument);
            let exact = [
                HotId::List, HotId::Tuple, HotId::Dict, HotId::Str,
                HotId::Bytes, HotId::ByteArray, HotId::Range,
            ]
            .into_iter()
            .any(|id| instance.hot_type_is(id, argument_type));
            if exact {
                if let Some(length) = instance.length_of(argument) {
                    let result = instance.new_int(length as i64);
                    for argument in args {
                        // SAFETY: 实参由本次调用交出。
                        unsafe { instance.release_object(argument.as_ptr()) };
                    }
                    for (key, value) in kwargs {
                        unsafe {
                            instance.release_object(key.as_ptr());
                            instance.release_object(value.as_ptr());
                        }
                    }
                    return Ok(result);
                }
            }
        }
    }
    // 本层接线的可调用：函数、**类型对象**（`OM-11` 的 `new` 槽）与**绑定方法**。
    // 内建可调用对象（`builtin_function_or_method`）随后补。
    // `OM-11` 的 `call` 槽：类型自带调用语义（宿主函数一类走这条）
    // SAFETY: callable 是存活对象。
    // **类调用（`C(...)`）与元类型自身调用（`type(x)`）要分开** ✓（第 183 轮实证 ✓）：
    // `C` 的**类型**是元类型 ✓ ⇒ 若照抄元类型的 call 槽 ✗，`C(...)` 会被**劫走** ✗
    //（实测：13 条语料当场红 ✗，`TypeError: cannot create 'type' instances` ✓）。
    // 所以：**只有元类型自己**（self-typed ✓）被调用时才走 call 槽 ✓；其余**一切类**一律走**实例化** ✓。
    let callable_is_metatype = instance.is_type_object(callable)
        && unsafe { callable.as_ref() }.ty().as_ptr() == callable.as_ptr().cast::<TypeObject>();
    let call_slot = if instance.is_type_object(callable) && !callable_is_metatype {
        None
    } else {
        unsafe { ty.as_ref() }.slots().call
    };
    // **A-4 P4b-2**：容器 repr/str 的 CALL 期间"允许 worklist 挂起"守卫（任何返回都会清位）。
    let mut _repr_arm: Option<ReprArmGuard<'_>> = None;
    // **A-4 P4**：`repr(obj)` 的用户脚本 `__repr__` ⇒ 挂起（仅外层字节码 CALL 直命中 repr）。
    if !callable_is_metatype
        && unsafe { callable.as_ref() }.ty()
            == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_fn 已登记")
        && args.len() == 1
        && kwargs.is_empty()
        && outer_call_authorized(instance, callable)
    {
        // SAFETY: 类型身份刚确认 ⇒ `BuiltinFunctionObject` 载荷。
        let builtin = unsafe { &*callable.as_ptr().cast::<crate::builtin_objects::BuiltinFunctionObject>() };
        if builtin.name() == "repr" {
            if let Some((dunder, this, dunder_name)) =
                text_dunder(instance, args[0], "__repr__")
            {
                return suspend_text_call(
                    instance, dunder, this, dunder_name, "__repr__", args, kwargs, opcode,
                );
            }
            // **A-4 P4b-2**：参数是内建容器（A-1 worklist 路径）⇒ 允许 worklist 在元素脚本
            // dunder 处挂起；真正挂起由 `container_repr` 消费这个置位。
            if crate::builtin_objects::repr_worklist::inline_kind(instance, args[0]).is_some() {
                if let Some(caller) = instance.current_frame() {
                    // SAFETY: caller 是正在执行本次调用的帧，存活。
                    let frame = unsafe { &*caller.as_ptr().cast::<Frame>() };
                    frame.set_native_plan_armed(true);
                    _repr_arm = Some(ReprArmGuard { frame });
                }
            }
        }
    }
    if let Some(slot) = call_slot {
        // SAFETY: 槽位契约见 `CallFn`（借用视图 ＋ 新引用返回值）。
        let result = unsafe { slot(callable.as_ptr(), bound_self, &args, &kwargs, instance) };
        for argument in args {
            release(instance, argument);
        }
        for (key, value) in kwargs {
            release(instance, key);
            release(instance, value);
        }
        return result;
    }

    let callable_type_ok = ty == instance.hot_type(HotId::Function).expect("function 已登记")
        || instance.is_type_object(callable)
        || ty == instance.hot_type(HotId::Method).expect("method 已登记")
        || ty == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记");
    // **`__call__`**（第 593 轮真缺口 ✓）：参照的调用协议里，**实例**只要有 `__call__` 就可调用 ✓
    // （先前 core 里**一处都没有** ✗ ⇒ 任何带 `__call__` 的用户类都报
    // `TypeError: 'X' object is not callable` ✗；`_sre.template` 要返回的**模板可调用对象**也压在这上面 ✓）。
    // 走**同一条属性通道** ✓（`attribute_lookup` ✓，与 `TS-44` 的其它方法一致 ✓）；`this` 就是 self ✓。
    if !callable_type_ok {
        if let Some(found) = attribute_lookup_swallowing(instance, callable, "__call__") {
            let (function, this) = match found {
                Attribute::Method { function, this } => (function, this),
                Attribute::Value(method) | Attribute::Owned(method) => (method, callable),
            };
            // **`self_or_null` 那一格就是位置实参** ✓（第 625 轮真 bug 修 ✗）：装饰器应用编译成
            // `[装饰器, 被装饰对象] CALL 0` ✓（参照 `dis` 实测 ✓）⇒ 被装饰对象落在 `self_or_null` 槽 ✓，
            // 对"**非绑定**可调用"它就是**第一个位置实参** ✓。先前这一格在这条路上被**整格丢掉** ✗ ⇒
            // `@obj`（`obj` 带 `__call__`）报 `__call__() missing 1 required positional argument` ✓；
            // `functools.wraps` 返回的 `partial` 正是这么被套到 `reduce` 上的 ✓（实测它进 `__call__`
            // 时 `args＝()` ✗）。
            let mut call_args = args;
            if let Some(forwarded) = bound_self {
                // **借用要变成实参表那份**（`P3-41` round 43 修 ✗）：`call_args` 是**转移**语义 ⇒
                // 直接塞借用指针会让被调方释放掉调用方那份 ⇒ 双重释放（实测 `import unittest` 崩：
                // `malloc(): unaligned tcache chunk detected`）。先 incref，调用方之后再还自己那份 ✓。
                // SAFETY: forwarded 由调用方保证存活。
                unsafe { instance.incref_object(forwarded.as_ptr()) };
                call_args.insert(0, forwarded);
            }
            // **A-4 P2**：外层字节码 CALL 的目标就是这个可调用实例 ⇒ 内层 `__call__` 的脚本帧
            // 交给驱动；返回值就是 CALL 的结果（`CallCompletion::Result`）。
            let _completion = if outer_call_authorized(instance, callable) {
                CallCompletionGuard::install(instance, FrameCallCompletion::Result)
            } else {
                None
            };
            return call_callable(instance, function, Some(this), call_args, kwargs, opcode);
        }
        // **`tp_call` 沿 MRO 继承** ✓（task-7）：上面只查了**精确类型**的 `call` 槽 ✗ ——
        // 参照的 `tp_call` 在**建子类时从基类继承** ✓（`class KeyedRef(weakref.ref)` 的实例照旧
        // 可调用 ✓）。动因：`Lib/importlib/_bootstrap.py` 的 `_WeakValueDictionary` 把嵌套
        // `KeyedRef` 放进 `data` 并在 `data[key]()` 里调用 ✓ —— 先前报
        // `TypeError: 'KeyedRef' object is not callable` ✗ ⇒ `importlib.import_module` 进
        // `_ModuleLock`（第二跳）就崩 ✗。
        // **只在"实例调用"这条路上找** ✓：类对象（含元类实例）走下面的实例化分派 ✓，
        // 且它们已在上面 `callable_type_ok` 判为 true ⇒ 到不了这里 ✓。
        // **`__call__` 优先** ✓：上面那条属性通道已先试过（`__call__` 在参照里就是"在更近的类上
        // 定义 tp_call 槽"的同义物 ✓），到这里说明整条 MRO 都没有 `__call__` ✓ ⇒ 才退到原生槽 ✓。
        if let Some(slot) = inherited_call_slot(ty) {
            // SAFETY: 槽位契约见 `CallFn`（借用视图 ＋ 新引用返回值）；`callable` 仍是原对象 ✓。
            let result = unsafe { slot(callable.as_ptr(), bound_self, &args, &kwargs, instance) };
            for argument in args {
                release(instance, argument);
            }
            for (key, value) in kwargs {
                release(instance, key);
                release(instance, value);
            }
            return result;
        }
    }
    if !callable_type_ok {
        for value in args {
            release(instance, value);
        }
        for (key, value) in kwargs {
            release(instance, key);
            release(instance, value);
        }
        // 实测：不可调用的对象被调用 ⇒ `TypeError: '<类型名>' object is not callable`
        // （此前报的是 VM 级的 `Unsupported`，属"没有实测口径就当没实现"；现在照参照报）
        // SAFETY: callable 是存活对象。
        let name = instance.type_name(unsafe { callable.as_ref() }.ty());
        return Err(raise_builtin(
            instance,
            "TypeError",
            &format!("'{name}' object is not callable"),
        ));
    }

    // **类型对象被调用**（`list()`／`ValueError("x")`）：走类型自己的 `new` 槽（`OM-11`／`OM-14`），
    // 然后按 `OM-14` 找 `__init__`（Python 子类的覆写就落在那里）。
    // SAFETY: callable 是存活对象。
    // **`is_type_object` 才是对的判据** ✓（第 269 轮真 bug ✗）：先前要求"元类型**恰好是** `type`" ✗
    // ⇒ 元类型是 **Python 类**（`ABCMeta` 一族 ✓）的类被当成**不可调用** ✗（实测 `Lib/os.py` 的
    // `_Environ(...)` ⇒ `TypeError: 'ABCMeta' object is not callable` ✗）。一切**类对象**都该走实例化 ✓。
    if instance.is_type_object(callable) {
        // **`CALL` 的 `self` 槽：对"类调用"是第一个位置实参** ✓（第 279 轮真 bug 修 ✗）。
        // 参照的**装饰器**写法 `@property\ndef g(self): …` 产的是 `LOAD_NAME property; <函数>; CALL 0`
        // ✓ —— 那里**没有** `PUSH_NULL` ✓，函数落在 `self` 槽上 ✓，参照按 `property(g)` 解析 ✓
        //（实测 `dis` ✓）。先前这一支**丢掉** `bound_self` ✗ ⇒ `property(fget)` 的 `fget` 永远是 `None` ✗
        // ⇒ `@property` 描述的属性统统坏掉 ✗（与 `CHANGELOG` 里 `D.__new__(cls, a)` 报"缺 1 个实参"同源 ✓）。
        let mut args = args;
        if let Some(self_object) = bound_self {
            // 契约：`bound_self` 是**借用**（调用方持有）⇒ 为实参表新增一份 ✓
            // SAFETY: self_object 由调用方保证存活。
            unsafe { instance.incref_object(self_object.as_ptr()) };
            args.insert(0, self_object);
        }
        let class = callable.cast::<TypeObject>();
        // **A-4 P4**：`str(obj)` 的用户脚本 `__str__`（无则回退脚本 `__repr__`）⇒ 挂起；
        // 仅外层字节码 CALL 直命中内建 `str`、单实参、无关键字。
        if bound_self.is_none()
            && class == instance.singletons().str_type()
            && args.len() == 1
            && kwargs.is_empty()
            && outer_call_authorized(instance, callable)
            && instance.type_of(args[0]) != instance.singletons().str_type()
        {
            if let Some((dunder, this, dunder_name)) =
                text_dunder(instance, args[0], "__str__")
            {
                return suspend_text_call(
                    instance, dunder, this, dunder_name, "__str__", args, kwargs, opcode,
                );
            }
            // **A-4 P4b-2**：`str(容器)` 同样允许 A-1 worklist 在元素 dunder 处挂起。
            if crate::builtin_objects::repr_worklist::inline_kind(instance, args[0]).is_some() {
                if let Some(caller) = instance.current_frame() {
                    // SAFETY: caller 是正在执行本次调用的帧，存活。
                    let frame = unsafe { &*caller.as_ptr().cast::<Frame>() };
                    frame.set_native_plan_armed(true);
                    _repr_arm = Some(ReprArmGuard { frame });
                }
            }
        }
        // **A-4 P2：自定义元类 `__call__`**（参照：`C(...)` → `type(C).__call__(C, *args, **kw)`）。
        // 只在"外层字节码 CALL 直接命中本类"时派发（`outer_call_authorized`）：元类 `__call__`
        // 里再走 `super().__call__` 的嵌套实例化不会被再次劫走（避免自递归）。
        if outer_call_authorized(instance, callable) {
            // SAFETY: callable 是存活对象。
            let metaclass = unsafe { callable.as_ref() }.ty();
            let custom_meta_call = instance
                .type_lookup_owner(metaclass, "__call__")
                .is_some_and(|(owner, _)| Some(owner) != instance.hot_type(HotId::Type));
            if custom_meta_call {
                if let Some(found) = attribute_lookup_swallowing(instance, callable, "__call__") {
                    let (function, this) = match found {
                        Attribute::Method { function, this } => (function, this),
                        Attribute::Value(method) | Attribute::Owned(method) => (method, callable),
                    };
                    let _completion = CallCompletionGuard::install(
                        instance,
                        FrameCallCompletion::Result,
                    );
                    return call_callable(instance, function, Some(this), args, kwargs, opcode);
                }
            }
        }
        // SAFETY: class 由注册表持有。
        let new_slot = unsafe { class.as_ref() }.slots().new;
        // SAFETY: 类型名由注册表持有，存活。
        let class_name = unsafe { class.as_ref() }.name().to_owned();
        let Some(new_slot) = new_slot else {
            let message = format!("cannot create '{class_name}' instances");
            for argument in args {
                release(instance, argument);
            }
            for (key, value) in kwargs {
                release(instance, key);
                release(instance, value);
            }
            return Err(raise_builtin(instance, "TypeError", &message));
        };
        // **`bool(x=10)` ⇒ TypeError** ✓（round 47；参照 `bool() takes no keyword arguments`）。
        // 本层 `NewFn` 契约里没有关键字一路 ⇒ 关键字会被静默丢掉 ✗（`test_bool.test_keyword_args`
        // 钉住）。先只收 `bool`（参照里 `float`／`list` 同款、`int`／`str` 是另一句 TypeError，
        // 那些留给后续轮按类型收口 —— 别在这里一刀切 ✗）。
        // **`list(...)` 一族的关键字**（round 110）：参照 `list() takes no keyword arguments` ✓
        //（`test_list.test_keyword_args`／`test_keywords_in_subclass` 钉住：普通子类同罪；
        // 子类若**自己**定义了 `__init__`／`__new__`，关键字归用户代码 ⇒ 不在这一档拒绝 ✓）。
        let list_like = instance.hot_type(HotId::List)
            .is_some_and(|list_type| instance.is_subtype(class, list_type));
        let user_constructor = instance
            .type_lookup_owner(class, "__init__")
            .map(|(owner, _)| {
                Some(owner) != instance.hot_type(HotId::Object)
                    && Some(owner) != instance.hot_type(HotId::List)
            })
            .unwrap_or(false)
            || instance
                .type_lookup_owner(class, "__new__")
                .map(|(owner, _)| {
                    Some(owner) != instance.hot_type(HotId::Object)
                        && Some(owner) != instance.hot_type(HotId::List)
                })
                .unwrap_or(false);
        if list_like && !kwargs.is_empty() && !user_constructor {
            for argument in args {
                release(instance, argument);
            }
            for (key, value) in kwargs {
                release(instance, key);
                release(instance, value);
            }
            return Err(raise_builtin(
                instance,
                "TypeError",
                "list() takes no keyword arguments",
            ));
        }
        if class_name == "bool" && !kwargs.is_empty() {
            for argument in args {
                release(instance, argument);
            }
            for (key, value) in kwargs {
                release(instance, key);
                release(instance, value);
            }
            return Err(raise_builtin(
                instance,
                "TypeError",
                "bool() takes no keyword arguments",
            ));
        }
        // **覆写优先、槽兜底**（第 605 轮真 bug 修 ✗）：参照的 `type.__call__` 只做
        // `cls.__new__(cls, *args)` ✓ —— 槽只是"C 层默认实现" ✓ ⇒ 有 Python 级 `__new__` 覆写时
        // **不能先调槽** ✗（否则 `class N(int)` 覆写 `__new__(cls, value, name)` 时槽先吃全部实参 ✓
        // ⇒ `int_new` 的 `base` 收到 `"three"` ✗，`Lib/re/_constants.py:70` 实测同型 ✓）。
        // **"我们自己挂的默认 `__new__`"按原生函数指针认** ✓（第 410 轮，task-21 G2 ✓）：
        // 先前只与 `type.__new__`／`object.__new__` 比**对象指针** ✗ ⇒ 给 `int/str/float/bytes/`
        // `list/dict/set` 挂上"自己的构造实现"后会被当成**用户覆写** ✗ ⇒ 先调它、再调一次
        // `__init__` ⇒ 语义错 ✓。现在统一交给 `is_default_new` ✓（那一处是"哪些是我们挂的"的
        // **一处真相** ✓）。
        // **类体里的 `__new__` 已被 `type.__new__` 包成 `staticmethod`** ✓（第 411 轮，task-22 ✓）：
        // 取值/分派都要**剥开**它 ✓（参照的 `cls.__new__` 属性访问也是剥开的 ✓；直接调用
        // `staticmethod` 对象则报 `'staticmethod' object is not callable` ✓ —— 别把包装体当可调用 ✗）。
        let override_new = instance
            .type_lookup(class, "__new__")
            .map(|found| {
                if instance.type_name(instance.type_of(found)) == "staticmethod" {
                    // SAFETY: 类型身份刚确认 ⇒ `StaticMethodObject` 载荷；内层函数由它持有，存活。
                    unsafe { &*found.as_ptr().cast::<crate::builtin_objects::StaticMethodObject>() }
                        .function()
                } else {
                    found
                }
            })
            .filter(|found| !crate::builtin_objects::is_default_new(instance, *found));
        // SAFETY: 槽位由类型提供，契约见 `NewFn`。
        let created_from_slot: Option<NonNull<Header>> = if override_new.is_none() {
            Some(match unsafe { new_slot(class, &args, instance) } {
            Ok(created) => created,
            // `OM-11` 扩（裁决）：失败由**槽位**给原因，这里**直接透传**（不再由调用点猜
            // "cannot create '<类名>' instances" 那句话）
            Err(error) => {
                for argument in args {
                    release(instance, argument);
                }
                for (key, value) in kwargs {
                    release(instance, key);
                    release(instance, value);
                }
                return Err(error);
            }
            })
        } else {
            None
        };
        // **`__new__` 分派**（`OM-14` 的"子类分派槽位"里 Python 侧那一半）。
        //
        // 实测口径：
        // - `__new__` 只可能在**类字典**里（`object` 不带默认 `__new__`，故查到的一定是覆写）
        // - 它拿到 `(cls, *args, **kwargs)`；返回值**不是**本类实例时 `__init__` **不**被调用
        //   （实测：`__new__` 返回 `42` 时 `B()` 就是 `42`）
        // - 返回值是本类（或子类）实例时照常调 `__init__`，且 `__init__` **仍拿到原实参**
        //
        // 所有权：`call_callable` 是**转移**语义（它消耗实参表），所以给 `__new__` 的那一份
        // 要自己新增；原引用留给 `__init__`，没走到 `__init__` 就归还。
        // **`type.__new__` 不算** ✗（第 190 轮真 bug 修复 ✓）：上面那行注释写的口径是
        // "`__new__` 只可能在**类字典**里" ✓，但自从 `type` 的命名空间里挂上 `__new__`（第 179 轮 ✓）
        // 之后，这里的查找会**翻到"元类型那一层"** ✗ ⇒ 于是**任何** `C()` 都变成
        // `type.__new__(C)` ✓（**1 个实参** ✗）⇒ 而 `type.__new__` 要 ≥3 个 ⇒ 报
        // "实际 0 个" 一类的怪错 ✓（实测：`import os` 就撞它 ✓）。
        // ⇒ 与第 179 轮元类那条同款处理 ✓：**是我们挂的那个就跳过** ✓，走默认实例化 ✓。
        // **`type.__new__` 与 `object.__new__` 都不算** ✗（第 193 轮补上后一半 ✓）：参照的实例化走的是
        // **类型自己的 `new` 槽** ✓（`list.__new__` 是**它自己**的 ✓，不是 `object.__new__` ✓）⇒
        // 这两个"我们自己挂的"默认实现只应作为**属性**存在 ✓（`@object.__new__` 那类用法 ✓），
        // **不参与**实例化分派 ✓；否则内建类型一被构造就撞"多给了实参" ✗（实测十多条语料当场变红 ✓）。
        let created = if let Some(constructor) = override_new {
            let mut call_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len() + 1);
            // SAFETY: constructor 由类型字典持有；class 在注册表里；实参由调用方保证存活。
            unsafe {
                instance.incref_object(constructor.as_ptr());
                instance.incref_object(class.cast::<Header>().as_ptr());
            }
            call_args.push(class.cast::<Header>());
            for argument in args.iter().copied() {
                // SAFETY: 同上。
                unsafe { instance.incref_object(argument.as_ptr()) };
                call_args.push(argument);
            }
            let mut constructor_kwargs: Vec<(NonNull<Header>, NonNull<Header>)> =
                Vec::with_capacity(kwargs.len());
            for (key, value) in kwargs.iter().copied() {
                // SAFETY: 同上。
                unsafe {
                    instance.incref_object(key.as_ptr());
                    instance.incref_object(value.as_ptr());
                }
                constructor_kwargs.push((key, value));
            }
            // **构造器抛错 ⇒ 本次调用自己那份实参要还**（task-14 #f 同族真泄漏）：
            // `call_args`／`constructor_kwargs` 是给构造器的**新增**引用（转移给 `call_callable`
            // 由它按约归还 ✓），而**外层** `args`／`kwargs` 仍归本函数 ⇒ 先前 `?` 直接上抛，
            // 这两份没还 ⇒ 每失败一次漏一份（实测 `tuple(Plain())` ×2 千漏 2 千个 `Plain`：
            // `tuple_new_native` 不在 `is_default_new` 的名单里 ⇒ 走这条覆写支 ✓）。
            let created = match call_callable(
                instance,
                constructor,
                None,
                call_args,
                constructor_kwargs,
                opcode,
            ) {
                Ok(created) => created,
                Err(error) => {
                    for argument in args.iter().copied() {
                        release(instance, argument);
                    }
                    for (key, value) in kwargs.iter().copied() {
                        release(instance, key);
                        release(instance, value);
                    }
                    return Err(error);
                }
            };
            // SAFETY: created 是新引用，存活。
            let is_instance = instance.is_subtype(unsafe { created.as_ref() }.ty(), class);
            if is_instance {
                if let Err(error) = reject_abstract_instantiation(instance, class, &class_name) {
                    release(instance, created);
                    for argument in args.iter().copied() {
                        release(instance, argument);
                    }
                    for (key, value) in kwargs.iter().copied() {
                        release(instance, key);
                        release(instance, value);
                    }
                    return Err(error);
                }
            }
            let initializer = if is_instance {
                instance.type_lookup(class, "__init__")
            } else {
                None
            };
            match initializer {
                Some(initializer) => {
                    let mut init_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len() + 1);
                    // SAFETY: initializer 由类型字典持有；created 是新引用；实参仍归本函数。
                    unsafe {
                        instance.incref_object(initializer.as_ptr());
                        instance.incref_object(created.as_ptr());
                    }
                    init_args.push(created);
                    // 原实参与关键字实参转交给 `__init__`
                    init_args.extend(args.iter().copied());
                    // **`__init__` 抛错 ⇒ 本函数持有的 `created` 要还**（`init_args`／`kwargs`
                    // 已转移给 `call_callable`，由它按约归还 ✓；`created` 是构造函数交出的新引用，
                    // 先前 `?` 上抛时漏还 ⇒ 每失败一次漏一个实例）。
                    // **A-4 P2**：外层 CALL 直接命中本类时，`__init__` 的脚本帧交给驱动
                    // （`call_initializer` 内部置完成模式并校验返回值必须为 `None`）。
                    if let Err(error) = call_initializer(
                        instance,
                        class,
                        created,
                        initializer,
                        init_args,
                        kwargs,
                        opcode,
                    ) {
                        release(instance, created);
                        return Err(error);
                    }
                    // 形参所有权（round 98 起默认）：帧已归还实参 ⇒ 不再补这一份（`PYAWA_FRAME_OWN=0` 才补）。
                    if !crate::instance::frame_own_params() {
                        let own_finalizer = instance
                            .type_lookup_owner(class, "__del__")
                            .is_some_and(|(owner, _)| owner == class);
                        if instance.type_name(instance.type_of(initializer)) == "function"
                            && !own_finalizer
                        {
                            release(instance, created);
                        }
                    }
                }
                None => {
                    // 没有 `__init__`：把调用方那份实参归还
                    for argument in args.iter().copied() {
                        release(instance, argument);
                    }
                    for (key, value) in kwargs.iter().copied() {
                        release(instance, key);
                        release(instance, value);
                    }
                }
            }
            return Ok(created);
        } else {
            // 没有覆写 ⇒ 上面槽已给出实例 ✓
            created_from_slot.expect("槽路径已给出实例")
        };

        // **抽象类拦截**（round 64）：参照在 `object.__new__` 里就报 ✓。
        if let Err(error) = reject_abstract_instantiation(instance, class, &class_name) {
            release(instance, created);
            for argument in args.iter().copied() {
                release(instance, argument);
            }
            for (key, value) in kwargs.iter().copied() {
                release(instance, key);
                release(instance, value);
            }
            return Err(error);
        }

        // `__init__`（`OM-14`：子类覆写要生效）。找到就"实例在先、实参在后"地调它。
        // **默认的 `object.__init__` 不算"有 `__init__`"**（第 310 轮）：它是本轮才挂上去的
        // （为了"在类型对象上取 dunder" ✓）⇒ 若不排除，`class C: pass` 的 `C(1)` 就会走"调
        // `__init__`"这条路 ⇒ **不再**报 `C() takes no arguments` ✗（`type_call` 那道测试当场变红 ✓）。
        let default_init = instance.hot_type(HotId::Object)
            .and_then(|object| instance.type_lookup(object, "__init__"));
        let initializer = instance
            .type_lookup(class, "__init__")
            .filter(|found| Some(*found) != default_init);
        if let Some(initializer) = initializer {
            let mut call_args: Vec<NonNull<Header>> = Vec::with_capacity(args.len() + 1);
            // SAFETY: initializer 由类型字典持有，存活；这里新增一份引用交给调用。
            unsafe { instance.incref_object(initializer.as_ptr()) };
            // SAFETY: created 是刚拿到的新引用；调用方那份由 `call_callable` 的返回交出，
            // 这里额外加一份给实参表。
            unsafe { instance.incref_object(created.as_ptr()) };
            call_args.push(created);
            call_args.extend(args.iter().copied());
            // **`__init__` 抛错 ⇒ 本函数持有的 `created` 要还**（同覆写支的口径：`call_args`／
            // `kwargs` 已转移给 `call_callable`，它按约归还；`created` 是槽位交出的新引用）。
            // **A-4 P2**：外层 CALL 直接命中本类时，`__init__` 的脚本帧交给驱动；
            // 其余情况照旧嵌套，返回值必须为 `None`（否则参照报 TypeError）。
            if let Err(error) = call_initializer(
                instance,
                class,
                created,
                initializer,
                call_args,
                kwargs,
                opcode,
            ) {
                release(instance, created);
                return Err(error);
            }
            // 形参所有权（round 98 起默认）：帧已归还实参 ⇒ 不再补这一份（`PYAWA_FRAME_OWN=0` 才补）。
            if !crate::instance::frame_own_params() {
                let own_finalizer = instance
                    .type_lookup_owner(class, "__del__")
                    .is_some_and(|(owner, _)| owner == class);
                let is_function_initializer =
                    instance.type_name(instance.type_of(initializer)) == "function";
                if is_function_initializer && !own_finalizer {
                    release(instance, created);
                }
            }
            // initializer 的那份引用由 `call_callable` 接手（它内部会按需释放）
        } else {
            // 没有 `__init__`，且走的是**通用分配**（`attribute_new`）时，带实参创建就是错的
            // （实测 `Empty(1)` ⇒ `Empty() takes no arguments`）。
            //
            // 判据必须限定在通用分配上：内建类型（`ValueError('x')` 一类）的 `new` 槽是自己的
            // 实现、本来就能吃实参，不该被这条规则误伤。用**类型标志**而不是比较函数指针
            // （`rustc` 明说函数地址不保证唯一）。
            // SAFETY: class 由注册表持有。
            let generic_allocation = unsafe { class.as_ref() }.has_generic_allocation();
            // **参照的实现规则**（第 229 轮修 ✗）：`X() takes no arguments` 只该在"`__new__` 是
            // `object.__new__`（没被覆盖）+ `__init__` 也没被覆盖"时出现 ✓；**覆盖了 `__new__`** 的
            // 类型（如 `module` ✓ —— 它的 `new` 槽是 `attribute_new` ✓）**允许**多余实参 ✓。
            // 先前一律按"通用分配"报错 ✗ ⇒ `types.ModuleType("x")` 报
            // `TypeError: module() takes no arguments` ✗（`Lib/` 里造模块对象的写法就断在这 ✓）。
            let overrides_new = instance.hot_type(HotId::Module)
                .map(|module_type| module_type.cast::<crate::TypeObject>() == class)
                .unwrap_or(false);
            // **参照语义**（第 247 轮补 ✓）：`module("名字")` 走的是"覆盖了 `__new__`"这条路 ✓
            // ⇒ `object.__init__` 允许并忽略多余实参 ✓，但参照的 `module.__init__` 会**把名字记下** ✓
            //（实测 `types.ModuleType("x").__name__ == "x"` ✓）。这里补上这一步 ✓。
            if overrides_new && !args.is_empty() {
                if let Some(name) = instance.text_of(args[0]).map(|text| text.to_owned()) {
                    let value = instance.new_str(&name);
                    crate::executor::runtime::discard_exec_result(
                        instance,
                        crate::executor::protocol::instance_attribute_set(
                            instance,
                            created,
                            "__name__",
                            value,
                            0,
                        ),
                    );
                }
            }
            let exception_subclass = instance.hot_type(HotId::BaseException)
                .is_some_and(|base| instance.is_subtype(class, base));
            if generic_allocation
                && !overrides_new
                && !exception_subclass
                && (!args.is_empty() || !kwargs.is_empty())
            {
                for argument in args {
                    release(instance, argument);
                }
                for (key, value) in kwargs {
                    release(instance, key);
                    release(instance, value);
                }
                release(instance, created);
                let message = format!("{class_name}() takes no arguments");
                return Err(raise_builtin(instance, "TypeError", &message));
            }
            for argument in args {
                release(instance, argument);
            }
            for (key, value) in kwargs {
                release(instance, key);
                release(instance, value);
            }
        }
        return Ok(created);
    }

    // **先剥绑定方法**：剥出来的可能是函数（下面按"绑定位置参数"调），也可能是**原生**
    // （走原生分支、self 当 `bound` 递进去）。顺序很要紧——原生的
    // `BuiltinFunctionObject` 与 `FunctionObject` 布局不同，先当函数读会读到错位的内存
    // （症状是"misaligned pointer dereference"）。
    //
    // **可以嵌套多层**（task-18 实测 ✗）：`classmethod(A().foo)` 的 `__func__` 本身就是一个
    // **绑定方法**（`MethodObject` 里再套 `MethodObject`）；`B.bar()` 在参照里等价
    // `A().foo(B)` ✓。先前只剥**一层** ✗ ⇒ 剩下的仍是 `method` 对象却按 `FunctionObject`
    // 读载荷 ✗ ⇒ `function_defaults` 的 `to_vec` 读到垃圾长度 ⇒ `capacity overflow`／
    // misaligned panic（官方 `test_decorators` 的 `test_bound_function_inside_classmethod` ✓）。
    //
    // 剥法照参照的 `MethodType(f, x)(*a) == f(x, *a)` ✓：**每层方法对象的 `this`** 都是
    // "下一层的第一个位置实参"，**最内层**的 `this` 才是真正的绑定 self ✓。
    // **调用方交来的 `bound_self` 在 callable 是方法对象时按旧口径丢弃** ✓ —— 那是内部调用点
    // （`iter_value` 的 `__iter__`、`call_dunder_method` 一族）给"**未绑定**函数"准备的 self；
    // 方法对象自带 `this` ✓，再塞一份会把 receiver 重复传进去 ✗（实测 `range` 迭代当场
    // `TypeError: range indices must be integers or slices, not range` ✗）。
    // SAFETY: callable 是存活对象。
    let method_type = instance.hot_type(HotId::Method).expect("method 已登记");
    let caller_bound_self = bound_self;
    let mut callable = callable;
    let mut args = args;
    let mut layer_self: Option<NonNull<Header>> = None;
    while unsafe { callable.as_ref() }.ty() == method_type {
        // SAFETY: 类型身份刚确认 ⇒ 载荷是 `MethodObject`；函数与实例都由它持有、存活
        //（方法对象各持一份引用 ⇒ 整条链在调用期间都活着 ✓）。
        let method = unsafe { &*callable.as_ptr().cast::<MethodObject>() };
        let inner = method.function();
        let this = method.this();
        if let Some(previous_layer) = layer_self {
            // 上一层方法对象的 `this` ⇒ 本层调用的**第一个位置实参** ✓（上面那条 `MethodType` 等式）。
            // 实参表按"转移语义"被下面的调用路径消费 ⇒ 这里先新增一份 ✓。
            // SAFETY: previous_layer 由上一层方法对象持有、存活。
            unsafe { instance.incref_object(previous_layer.as_ptr()) };
            args.insert(0, previous_layer);
        }
        layer_self = Some(this);
        callable = inner;
    }
    // 单层方法 ⇒ 最内层 `this` 就是它自己的绑定 self（与旧口径一致 ✓）；没有方法层 ⇒ 用调用方的。
    let bound_self = match layer_self {
        Some(innermost) => Some(innermost),
        None => caller_bound_self,
    };

    // **原生可调用对象**（`AB-24`：宿主函数与内建函数的落点）：实参以**借用视图**递进去，
    // 返回值是**新引用**。绑定方法形态在这里剥掉绑定并当第一个位置实参。
    // SAFETY: callable 是存活对象。
    if unsafe { callable.as_ref() }.ty() == instance.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记") {
        // SAFETY: 类型身份已确认。
        let native = unsafe { &*callable.as_ptr().cast::<BuiltinFunctionObject>() };
        let function = native.function();
        // **未绑定方法描述符**（round 151）：从**类型对象**上取内建方法（`list.__len__`）时，
        // 名字带 `descriptor:` 前缀 ⇒ 把**第一个位置实参**当 `self` ✓（参照的 method_descriptor ✓）。
        // 用名字前缀而不是加结构字段：`BuiltinFunctionObject::new` 由 `py_object!` 按字段生成，
        // 加字段要改 20+ 个调用点且动布局尺寸 ✓ —— 前缀是零成本约定（名字只在 repr 用 ✓）。
        let descriptor = native.name().starts_with("descriptor:");
        let (bound, forwarded) = if descriptor && bound_self.is_none() && !args.is_empty() {
            (Some(args[0]), &args[1..])
        } else {
            let bound = match bound_self {
                Some(self_object) => Some(self_object),
                None => None,
            };
            (bound, &args[..])
        };
        // SAFETY: 签名契约见 `NativeFn`（借用视图 ＋ 新引用返回值）。
        let result = unsafe { function(instance, bound, forwarded, &kwargs) };
        // 借用视图：实参的引用仍归本函数，调用完要按约归还
        for argument in args {
            release(instance, argument);
        }
        for (key, value) in kwargs {
            release(instance, key);
            release(instance, value);
        }
        // `bound` 是**借用**：不在这里释放（调用方持有；契约见本函数开头）
        return result;
    }

    // **W6-2**：直接借用函数载荷的 defaults/kwdefaults，不再每次 clone 一个 Vec。
    // SAFETY: 上面的类型分派已确认进入函数路径，callable 存活到本次调用结束。
    let function_object = unsafe { &*callable.as_ptr().cast::<FunctionObject>() };
    let code_header = function_object.code();
    let defaults = function_object.defaults();
    let kwdefaults = function_object.kwdefaults();
    // **`__globals__`**：函数帧的全局映射取自函数自己（`BC-57`）；`MAKE_FUNCTION` 时捕获。
    let function_globals = {
        // SAFETY: callable 是存活对象。
        let is_function = unsafe { callable.as_ref() }.ty() == instance.hot_type(HotId::Function).expect("function 已登记");
        if is_function {
            // SAFETY: 类型身份已确认。
            unsafe { &*callable.as_ptr().cast::<FunctionObject>() }.globals()
        } else {
            None
        }
    };
    // SAFETY: 函数持有一份对 code object 的引用，故它在函数存活期间有效。
    let code = unsafe { &*code_header.as_ptr().cast::<CodeObject>() };

    // **B Phase3**：极简函数／方法体内联（属性读写、全局 `g = g + 1; return g`），不建 Frame。
    if kwargs.is_empty()
        && defaults.is_empty()
        && kwdefaults.is_none()
        && function_object.closure_slice().is_empty()
        && code.flags() & 0x2a0 == 0
    {
        if let Some(result) = try_inline_attr_method(instance, code, bound_self, &args) {
            for argument in args {
                release(instance, argument);
            }
            return result;
        }
        if let Some(result) =
            try_inline_global_add1(instance, code, function_globals, bound_self, &args)
        {
            for argument in args {
                release(instance, argument);
            }
            return result;
        }
    }

    if let Some(self_object) = bound_self {
        // 契约：`bound_self` 是**借用**（调用方持有那份引用）；实参表由 `bind_arguments` 接手，
        // 故这里先为它新增一份。
        // SAFETY: self_object 由调用方保证存活。
        unsafe { instance.incref_object(self_object.as_ptr()) };
        args.insert(0, self_object);
    }

    let mut locals = code.take_frame_locals(code.nlocals());
    // **B Phase3**：精确位置实参、无默认／无 varargs／无 kwargs／无 kwonly ⇒ 直填 locals，跳过 bind 全表。
    let exact_positional = kwargs.is_empty()
        && defaults.is_empty()
        && kwdefaults.is_none()
        && !code.has_varargs()
        && !code.has_varkeywords()
        && code.kwonlyargcount() == 0
        && args.len() == code.argcount()
        && code.nlocals() >= code.argcount();
    if exact_positional {
        for (index, value) in args.into_iter().enumerate() {
            locals[index] = Some(value);
        }
    } else {
        bind_arguments(instance, code, args, kwargs, &defaults, kwdefaults, opcode, &mut locals)?;
    }

    // **帧类型是"内部"类型** ✓（不进探测表 ✓）⇒ 这里必须用 `type_named` ✗（用 `builtin_type` 会 panic ✓）。
    let frame_type = instance.hot_type(HotId::Frame)
        .expect("引导期已登记 frame 类型（内部类型 ✓）");
    let frame = instance.alloc_frame(Frame::for_code_with_locals(
        frame_type,
        &own_code(instance, code_header),
        locals,
    ));
    if let Some(mapping) = function_globals {
        // 帧接手的是**新引用**（`Frame::clear` 会释放它）
        // SAFETY: 映射由函数持有，存活。
        unsafe { instance.incref_object(mapping.as_ptr()) };
        frame.get().set_globals(mapping);
    }

    // **建帧装闭包**（`CPython` 3.11+ 的时机）：第 i 个自由槽 ← 闭包元组第 i 项（cell 对象）
    // **整条闭包一次装完** ✓（第 637 轮真 bug 修 ✗）：先前是**逐条**调 `install_closure(&[cell])` ✗
    // —— 而 `install_closure` 自己会从**第一个** `Free` 槽开始按序装 ✓ ⇒ 每一次调用**都装到槽 0** ✗
    // ⇒ 第二个及之后的自由变量**永远拿到空 cell** ✓（实测 `def c(first, second=2): def inner():
    // return first + second` ⇒ 读 `second` 报 "free variable … 还没有值" ✗；`functools.lru_cache` 的
    // `decorating_function`（闭包 `maxsize`／`typed` ✓）同型 ✓ —— `import re` 就断在这 ✓）。
    let closure = function_object.closure_slice();
    for cell in closure.iter() {
        // SAFETY: cell 由函数的闭包持有，存活；帧要自己那份引用。
        unsafe { instance.incref_object(cell.as_ptr()) };
    }
    // SAFETY: 上面每条各新增一份引用，由 `install_closure` 接手 ✓。
    let _ = frame.get().install_closure(&closure);

    // **生成器／协程函数**（`CO_GENERATOR` ＝ 32、`CO_COROUTINE` ＝ 128，都实测过）：
    // `CALL` **不**跑函数体，而是把挂起的帧包成对应的对象交出去
    // （实测骨架：函数体第一条是 `RETURN_GENERATOR`，恢复时才从 `POP_TOP` 继续）。
    // 两者的载荷同形（一个挂起的帧 ＋ 标志），只是类型不同：`repr` 的词、以及协程**不是迭代器**。
    // **判定顺序**（round 219）：异步生成器（0x200）／协程（0x80）先于普通生成器（0x20）——
    // async 体的合成 `yield` 也会带 `0x20` 吗？规范上不带（参照 flags 0x203／0x83 ✓）；
    // 本层编译器已按 `is_async` 清掉 `0x20`，这里保持"先特例后普通"更稳 ✓。
    let wrapped_type = if code.flags() & 0x200 != 0 {
        Some("async_generator")
    } else if code.flags() & 0x80 != 0 {
        Some("coroutine")
    } else if code.flags() & 0x20 != 0 {
        Some("generator")
    } else {
        None
    };
    if let Some(type_name) = wrapped_type {
        frame.get().suspend()?;
        // 生成器要**自己持有一份帧的引用**（`GeneratorObject` 的 traverse／clear 会释放它）——
        // 漏了这一份，`call_callable` 一返回帧就被释放，生成器拿到的是悬垂指针。
        // SAFETY: frame 由本函数持有，这里新增一份引用交给生成器。
        unsafe { instance.incref_object(frame.as_ptr().cast::<Header>().as_ptr()) };
        let generator = instance.alloc(GeneratorObject::new(
            builtin_type(instance, type_name),
            frame.as_ptr().cast::<Header>(),
            Cell::new(false),
            Cell::new(false),
            Cell::new(false),
        ));
        let generator_header = generator.as_ptr().cast::<Header>();
        // **`f_generator` 反向引用**（round 83／round 315）：**借用**，不新增引用。
        // 生成器→帧是强引用；帧→生成器若也强引用就成环，生成器被丢弃后帧/局部变量
        // 要等 GC 才清（refcount 探针 +1）。`generator_clear` 会在释放帧前清这里。
        frame.get().set_generator_borrowed(Some(generator_header));
        return Ok(generator.into_raw().cast::<Header>());
    }

    // **调用深度记账**（第 319 轮）：本层的"调用"就是这里的 **Rust 递归** ✗ ⇒ 不设限的话
    // Python 层的深递归会顶穿**原生栈**（对拍测试线程的栈更小 ⇒ 那族 `-11` × 29 就是这么来的 ✓）。
    // 记账点选在**真正要跑函数体**之前 ✓（生成器那条**不算深度**：它只是把挂起的帧交出去 ✓）；
    // 出错路径与正常路径都要配对 `leave_call` ✓。
    if instance.enter_call().is_err() {
        return Err(instance.raise_builtin_error(
            "RecursionError",
            "maximum recursion depth exceeded",
        ));
    }
    // **S2（P0 起按帧）＋ A-4 P0 挂起内核**：只有**当前正在执行的帧**才是授权来源。
    //
    // 顺序很重要：先看挂起内核（opcode 需要这一次用户调用），再看字节码 CALL 的延迟目标
    // （S2 让 CALL 指令整体完成）。两者都由驱动 `execute_stack` 消费，且都**不新开原生 execute**。
    if let Some(caller_header) = instance.current_frame() {
        // SAFETY: `current_frame` 是正在执行本调用的帧（本调用发生在它的指令内），帧存活；
        // 帧类型由 CurrentFrameGuard 的安装点保证。
        let caller = unsafe { &*caller_header.as_ptr().cast::<Frame>() };
        if caller.suspension_armed() {
            if let Some(value) = caller.suspension_memo_hit(instance) {
                // 重放：这个脚本调用上次已经跑过 ⇒ 直接用上次的结果（不再执行）。
                instance.leave_call();
                // `frame` 由本函数拥有；return 时归还它那份引用（等价于"没跑函数体"）。
                return Ok(value);
            }
            // 第一次遇到本次用户调用 ⇒ 把准备好的帧交回驱动；父帧操作数仍在值栈上。
            caller.arm_suspension(false);
            let raw = frame.as_ptr().cast::<Header>();
            core::mem::forget(frame);
            return Err(ExecError::SuspendScriptCall { frame: raw });
        }
        // **A-4 P2**：`CALL` 的"内层脚本调用"完成模式（类实例化 `__init__`／实例 `__call__`）。
        // 只由本文件在**内层调用之前**一次性置位；消费后子帧返回值按模式完成 CALL。
        if let Some(mode) = caller.take_call_completion() {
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
            // **转移**这份帧引用给驱动（`Owned` 的 Drop 会释放；这里刻意不让它跑）。
            core::mem::forget(frame);
            return Err(ExecError::DeferredScriptCall {
                frame: raw,
                result_override,
                next_default,
                text_label,
                native_child,
            });
        }
        if caller.deferred_target() == Some(callable) {
            caller.set_deferred_target(None);
            instance.set_pending_function(Some(callable));
            let raw = frame.as_ptr().cast::<Header>();
            // **转移**这份帧引用给驱动（`Owned` 的 Drop 会释放；这里刻意不让它跑）。
            core::mem::forget(frame);
            return Err(ExecError::DeferredScriptCall {
                frame: raw,
                result_override: None,
                next_default: None,
                text_label: None,
                native_child: false,
            });
        }
    }
    static FRAME_DROP_DEBUG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let frame_debug = crate::diag::flag_cached("PYAWA_FRAME_DROP_DEBUG", &FRAME_DROP_DEBUG);
    if frame_debug {
        // SAFETY: frame 刚分配，存活；code 名用于过滤。
        let name = unsafe { &*code_header.as_ptr().cast::<crate::CodeObject>() }
            .name()
            .to_owned();
        eprintln!(
            "[frame-drop] begin code={name} ptr={:p} rc={}",
            frame.as_ptr(),
            frame.get().header.refcount()
        );
    }
    // JIT 自调用 ABI：当前函数对象在函数体执行期间可见；保留一份引用防被调用者提前释放。
    let previous_function = instance.current_function();
    let held_function = instance.retain(callable);
    instance.set_current_function(Some(held_function));
    let self_runner = instance.take_jit_self_runner();
    let outcome = if let Some(runner) = self_runner {
        match execute_with_jit_runner(instance, &frame, runner) {
            Ok(Some(value)) => Ok(ExecOutcome::Returned(value)),
            Ok(None) => execute(instance, &frame),
            Err(error) => Err(error),
        }
    } else {
        execute(instance, &frame)
    };
    instance.set_current_function(previous_function);
    // SAFETY: held_function 是本次 retain 的引用；当前帧已返回。
    unsafe { instance.release_object(held_function.as_ptr()) };
    instance.leave_call();
    if frame_debug {
        // SAFETY: frame 仍由本函数持有。
        let name = unsafe { &*code_header.as_ptr().cast::<crate::CodeObject>() }
            .name()
            .to_owned();
        eprintln!(
            "[frame-drop] end code={name} ptr={:p} rc={}",
            frame.as_ptr(),
            frame.get().header.refcount()
        );
    }
    let frame_rc_before_return = frame.get().header.refcount();
    let result = match outcome {
        Ok(ExecOutcome::Returned(value)) => Ok(value_into_raw(instance, value)),
        Ok(ExecOutcome::Yielded(_)) => Err(ExecError::Unsupported {
            opcode,
            what: "非生成器函数不该让出（码元被改坏了？）",
        }),
        Err(ExecError::Raised { exception }) => {
            // **逐帧展开回溯链**（round 84）：参照里异常穿过**每一个 Python 帧**都会往
            // `__traceback__` 链上补一条（`tb_frame` = 该帧、`tb_next` = 内层那条）✓；
            // 先前只有 `raise()` 在抛出帧挂一条 ✗ ⇒ `tb_next` 只剩 1 帧 ✗（`test_frame` 的
            // `make_frames` 沿 tb_next 走不到 outer/inner ⇒ 多格红 ✓）。
            // 时机：`execute` 返回时 `CurrentFrameGuard` 已把 `current_frame` 还原成**调用者**
            // ⇒ 这条 tb 的 `tb_frame` 正是调用者、行号停在 CALL 位置 ✓。
            crate::executor::runtime::attach_traceback(instance, exception.get());
            Err(ExecError::Raised { exception })
        }
        Err(other) => Err(other),
    };
    if frame_debug {
        // SAFETY: frame 仍由本函数持有（即将 drop）。
        eprintln!(
            "[frame-drop] before-drop ptr={:p} rc={frame_rc_before_return}",
            frame.as_ptr()
        );
    }
    // **显式落域**（round 196 诊断）：正常作用域结束也该落域；显式 `drop` 便于确认。
    drop(frame);
    result
}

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
const RESUME: u8 = 128;
const LOAD_FAST_BORROW: u8 = 86;
const LOAD_FAST_BORROW_LOAD_FAST_BORROW: u8 = 87;
const LOAD_ATTR: u8 = 80;
const STORE_ATTR: u8 = 110;
const LOAD_CONST: u8 = 82;
const LOAD_GLOBAL: u8 = 92;
const LOAD_SMALL_INT: u8 = 94;
const BINARY_OP: u8 = 44;
const STORE_GLOBAL: u8 = 115;
const RETURN_VALUE: u8 = 35;

/// 极简体最多 7 条指令（`GlobalAdd1`）；再多就肯定不是极简体。
const INLINE_BODY_MAX_STEPS: usize = 8;

/// B：把整段字节码解成 `(opcode, oparg)` 序列；解码失败或超长一律 `None`。
///
/// 归属：极简体判定**只认整段**——曾经只比对头尾，`def m(self, p): self.f = p;
/// self.g = 'x'` 就被当成 `AttrSet` 内联，后半截语句**静默不执行**
/// （实测 `asyncio` 的 `SubprocessStreamProtocol.connection_made` 被吞 ⇒ Windows
/// 子进程 `proc.stdout` 恒为 `None`）。
fn decoded_inline_body(code: &CodeObject) -> Option<Vec<(u8, u32)>> {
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
fn detect_inline_body(instance: &Instance, code: &CodeObject) -> crate::code::InlineBody {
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
fn try_inline_attr_method(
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
fn try_inline_global_add1(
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
