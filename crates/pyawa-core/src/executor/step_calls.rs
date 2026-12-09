//! `executor` 的 `step_calls` 域：调用、内建内联调用与函数对象。
//!
//! 从 `execute` 的分派臂**原样搬来**；由 `executor.rs` 的分派按 opcode 组调用。

use crate::HotId;
use super::*;

pub(super) fn step_calls<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, oparg: usize, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
        "DICT_MERGE" | "DICT_UPDATE" => step_calls_dict_merge(instance, frame, opcode_number, name),
        "CALL_FUNCTION_EX" => step_calls_call_function_ex(instance, frame, opcode_number, name),
        "CALL_INTRINSIC_1" => step_calls_call_intrinsic_1(instance, frame, oparg, opcode_number, name),
        "CALL_INTRINSIC_2" => step_calls_call_intrinsic_2(instance, frame, oparg, opcode_number, name),
        "LOAD_BUILD_CLASS" => step_calls_load_build_class(instance, frame, opcode_number, name),
        "LOAD_SPECIAL" => step_calls_load_special(instance, frame, oparg, opcode_number, name),
        "PUSH_NULL" => step_calls_push_null(instance, frame, name),
        "MAKE_FUNCTION" => step_calls_make_function(instance, frame, opcode_number, name),
        "SET_FUNCTION_ATTRIBUTE" => step_calls_set_function_attribute(instance, frame, oparg, opcode_number, name),
        "CALL" | "CALL_KW" => step_calls_call(instance, frame, oparg, opcode_number, name),
        _ => unreachable!("step_calls 的 opcode 分组之外的情况"),
    }
}

/// **`DICT_MERGE`／`DICT_UPDATE` 的源映射条目**（round 50）：`dict` 走快路；其余按**映射协议**
/// （`keys()` ＋ `__getitem__`）取 ✓。每项都是**新引用**（键值各一份）。
fn mapping_entries(
    instance: &Instance,
    source: NonNull<Header>,
) -> Result<Vec<(NonNull<Header>, NonNull<Header>)>, ExecError> {
    let source_type = unsafe { source.as_ref() }.ty();
    if source_type == instance.hot_type(HotId::Dict).expect("dict 已登记") {
        // SAFETY: 类型身份已确认。
        let dict = unsafe { &*source.as_ptr().cast::<DictObject>() };
        let mut entries = Vec::new();
        for (key, value) in dict.entries() {
            // SAFETY: 键值由源字典持有，这里各新增一份交给调用方。
            unsafe {
                instance.incref_object(key.as_ptr());
                instance.incref_object(value.as_ptr());
            }
            entries.push((key, value));
        }
        return Ok(entries);
    }
    let Some(keys_method) = attribute_optional(instance, source, "keys")? else {
        return Err(ExecError::Unsupported {
            opcode: 0,
            what: "不是映射（没有 keys）",
        });
    };
    let keys = crate::executor::call::call_value(instance, keys_method, &[], &[]);
    // SAFETY: keys_method 是新引用。
    unsafe { instance.release_object(keys_method.as_ptr()) };
    let keys = keys?;
    let iterator = match instance.iter_object(keys) {
        Ok(iterator) => iterator,
        Err(error) => {
            // SAFETY: keys 是本函数持有的新引用。
            unsafe { instance.release_object(keys.as_ptr()) };
            return Err(error);
        }
    };
    // SAFETY: keys 的引用由迭代器接手（`iter_object` 的契约是新增一份、keys 仍归本函数）。
    unsafe { instance.release_object(keys.as_ptr()) };
    let getitem = match attribute_optional(instance, source, "__getitem__")? {
        Some(method) => method,
        None => {
            // SAFETY: iterator 是本函数持有的新引用。
            unsafe { instance.release_object(iterator.as_ptr()) };
            return Err(ExecError::Unsupported {
                opcode: 0,
                what: "不是映射（没有 __getitem__）",
            });
        }
    };
    let mut entries = Vec::new();
    loop {
        let next = instance.advance_iterator(iterator);
        let key = match next {
            Ok(Some(key)) => key,
            Ok(None) => break,
            Err(error) => {
                // SAFETY: 两份引用都归本函数。
                unsafe {
                    instance.release_object(getitem.as_ptr());
                    instance.release_object(iterator.as_ptr());
                }
                return Err(error);
            }
        };
        let value = crate::executor::call::call_value(instance, getitem, &[key], &[]);
        // **成功时 `key` 的引用随条目一起转交** ✓（round 57 真 bug ✗）：先前无条件
        // `release_object(key)` ✗ ⇒ `entries` 里存的是**已释放的键**（引用计数归零）⇒ 之后
        // `insert_raw` 把死指针放进目标字典 ⇒ 字典释放时再放一次 ⇒ **堆损坏／UAF** ✓
        // （最小复现：`class MyDict(dict): pass; def s1(**kw): return kw` 循环
        //  `md = MyDict({'a':1,'b':2}); s1(**md)` ⇒ `test_extcall` 的间歇崩溃正是它 ✓）。
        // 只有出错路径才需要归还这份键 ✓。
        match value {
            Ok(value) => entries.push((key, value)),
            Err(error) => {
                // SAFETY: key 是新引用（成功路径已转交，这里只处理失败 ✓）。
                unsafe { instance.release_object(key.as_ptr()) };
                // SAFETY: 同上。
                unsafe {
                    instance.release_object(getitem.as_ptr());
                    instance.release_object(iterator.as_ptr());
                }
                return Err(error);
            }
        }
    }
    // SAFETY: 两份引用都归本函数。
    unsafe {
        instance.release_object(getitem.as_ptr());
        instance.release_object(iterator.as_ptr());
    }
    Ok(entries)
}

/// **被调对象的显示名**（round 50，`DICT_MERGE` 的参照报文要用）：
/// 函数／绑定方法／内建函数 ⇒ `模块.限定名()`（`builtins` 省前缀）；类型 ⇒ `名字()`；
/// 其余可调用实例 ⇒ 它的 `repr`（**不带** `()` —— 与参照实测一致 ✓）。
fn callee_display(instance: &Instance, callable: NonNull<Header>) -> Option<String> {
    if instance.is_type_object(callable) {
        // SAFETY: 刚判过是类型对象。
        let name = unsafe { &*callable.as_ptr().cast::<crate::TypeObject>() }.name().to_owned();
        return Some(format!("{name}()"));
    }
    let callable_type = unsafe { callable.as_ref() }.ty();
    let function_type = instance.hot_type(HotId::Function).expect("function 已登记");
    let method_type = instance.hot_type(HotId::Method);
    let builtin_type_obj = instance.hot_type(HotId::BuiltinFunctionOrMethod);
    let underlying = if callable_type == function_type {
        Some(callable)
    } else if Some(callable_type) == method_type {
        // SAFETY: 类型身份刚确认。
        Some(unsafe { &*callable.as_ptr().cast::<MethodObject>() }.function())
    } else if Some(callable_type) == builtin_type_obj {
        Some(callable)
    } else {
        None
    };
    if let Some(underlying) = underlying {
        let attribute = |name: &str| -> Option<String> {
            instance
                .attribute_optional_discarding(underlying, name)
                .and_then(|value| {
                    let text = instance.text_of(value).map(|text| text.to_owned());
                    // SAFETY: 刚取到的新引用。
                    unsafe { instance.release_object(value.as_ptr()) };
                    text
                })
        };
        let qualname = attribute("__qualname__").or_else(|| attribute("__name__"));
        if let Some(qualname) = qualname {
            let module = attribute("__module__");
            return Some(match module {
                Some(module) if module != "builtins" && !module.is_empty() => {
                    format!("{module}.{qualname}()")
                }
                _ => format!("{qualname}()"),
            });
        }
    }
    match instance.object_repr(callable) {
        Ok(text) => Some(text),
        Err(error) => {
            // `repr` 抛错时这份 `Err(Raised)` 也要还（task-18 `.ok()` 族；这里本就要"取不到就算了"）。
            crate::executor::runtime::discard_error(instance, &error);
            None
        }
    }
}

/// `DICT_MERGE | DICT_UPDATE` 的分派臂（从 `step_calls` 原样搬来）。
fn step_calls_dict_merge<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
            "DICT_MERGE" | "DICT_UPDATE" => {
                // 实测净 −1：把 TOS 那个映射并进 TOS1，然后弹掉 TOS。
                // `DICT_UPDATE` 覆盖同名键；`DICT_MERGE` 遇到同名键要报错 —— 那条消息在参照实现里
                // 带着**被调对象的限定名**（`__main__.f() got multiple values for keyword argument 'a'`
                // ✓）。被调对象在栈下 4 格（`[可调用, self|NULL, 实参, 目标 dict, 源映射]`）⇒
                // round 50 从这里取名字；先前如实报未接线 ✗。
                let is_merge = name == "DICT_MERGE";
                // 取被调对象的显示名（在弹栈**之前**取，源映射仍在 TOS ✓）。
                let callee = {
                    let snapshot = frame.get().stack_snapshot(instance);
                    if snapshot.len() >= 5 {
                        let callable = snapshot[snapshot.len() - 5];
                        callee_display(instance, callable)
                    } else {
                        None
                    }
                };
                let source = frame.get().pop(instance)?;
                let destination = frame.get().peek(instance)?;
                // SAFETY: destination 在帧值栈上，存活。
                if unsafe { destination.as_ref() }.ty() != instance.hot_type(HotId::Dict).expect("dict 已登记") {
                    // SAFETY: source 是新引用。
                    unsafe { instance.release_object(source.as_ptr()) };
                    return Err(ExecError::Unsupported {
                        opcode: opcode_number,
                        what: "DICT_MERGE／DICT_UPDATE 的目标必须是 dict（编译器保证）",
                    });
                }
                let entries = match mapping_entries(instance, source) {
                    Ok(entries) => entries,
                    Err(ExecError::Unsupported { .. }) => {
                        // **不是映射** ⇒ 参照的 TypeError：`DICT_MERGE`（调用实参）带被调对象与
                        // 类型名（`__main__.f() argument after ** must be a mapping, not int` ✓）；
                        // `DICT_UPDATE`（dict 显示 `{**x}`）是另一句 `'int' object is not a mapping` ✓
                        // （`test_unpack_ex` 的 doctest 逐字比较 ✓，round 52 实测）。
                        let source_type_name =
                            instance.type_name(unsafe { source.as_ref() }.ty()).to_owned();
                        // SAFETY: source 是新引用。
                        unsafe { instance.release_object(source.as_ptr()) };
                        let message = if is_merge {
                            let callee = callee.unwrap_or_else(|| "?".to_owned());
                            format!(
                                "{callee} argument after ** must be a mapping, not {source_type_name}"
                            )
                        } else {
                            format!("'{source_type_name}' object is not a mapping")
                        };
                        return Err(instance.raise_builtin_error("TypeError", &message));
                    }
                    Err(error) => {
                        // SAFETY: source 是新引用。
                        unsafe { instance.release_object(source.as_ptr()) };
                        return Err(error);
                    }
                };
                for (key, value) in entries {
                    // SAFETY: destination 在帧值栈上，存活；键值由本函数持有。
                    let destination_dict = unsafe { &*destination.as_ptr().cast::<DictObject>() };
                    let existing = destination_dict
                        .find_live_position_checked(|candidate| values_equal(instance, candidate, key))?;
                    if let Some(position) = existing {
                        if is_merge {
                            // 参照用 `%U`（`str(键)`）再套单引号 ⇒ `'a'`／`'1'`／`'('x',)'` ✓
                            // （round 62：先前用 `repr` 且**不加引号** ⇒ 非 str 键少一对引号 ✗）。
                            let key_text = instance
                                .object_str_native(key)
                                .unwrap_or_else(|_| "?".to_owned());
                            // SAFETY: 键值都是本函数持有的新引用。
                            unsafe {
                                instance.release_object(key.as_ptr());
                                instance.release_object(value.as_ptr());
                                instance.release_object(source.as_ptr());
                            }
                            let callee = callee.clone().unwrap_or_else(|| "?".to_owned());
                            return Err(instance.raise_builtin_error(
                                "TypeError",
                                &format!(
                                    "{callee} got multiple values for keyword argument '{key_text}'"
                                ),
                            ));
                        }
                        let (old_key, old_value) = destination_dict
                            .remove(position)
                            .expect("刚查到的位置");
                        release(instance, old_key);
                        release(instance, old_value);
                    }
                    destination_dict.insert_raw(key, value);
                }
                // SAFETY: source 是本函数持有的新引用。
                unsafe { instance.release_object(source.as_ptr()) };
            }
        _ => unreachable!("step_calls_dict_merge 只接收 DICT_MERGE | DICT_UPDATE"),
    }
    Ok(Step::Continue)
}

fn step_calls_call_function_ex<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
            "CALL_FUNCTION_EX" => {
                // 实测净 −3；栈自下而上是 `[可调用, self|NULL, 实参 tuple, 关键字 dict|NULL]`
                // （`f(*a)` 的发射里第二个 `PUSH_NULL` 就是"没有关键字"那一格）。
                // **被调对象的显示名**（round 50）：`argument after * must be an iterable` 的参照
                // 报文要带它（`__main__.f() argument after * must be an iterable, not int` ✓）。
                let callee = {
                    let snapshot = frame.get().stack_snapshot(instance);
                    if snapshot.len() >= 4 {
                        callee_display(instance, snapshot[snapshot.len() - 4])
                    } else {
                        None
                    }
                };
                let keyword_source = frame.get().pop(instance)?;
                let argument_source = frame.get().pop(instance)?;
                let self_or_null = frame.get().pop(instance)?;
                let callable = frame.get().pop(instance)?;
                // SAFETY: 都在帧值栈上（刚出栈），存活。
                let null = instance.singletons().null();
                let bound_self = if self_or_null == null {
                    None
                } else {
                    // SAFETY: 同上。
                    unsafe { instance.incref_object(self_or_null.as_ptr()) };
                    Some(self_or_null)
                };
                release(instance, self_or_null);

                // SAFETY: 类型身份检查在下面。
                let argument_type = unsafe { argument_source.as_ref() }.ty();
                // **实参可以是任意可迭代** ✓（第 149 轮实测参照：`f(*[1, 2])`／`f(*(i for i in (1, 2)))`
                //   都行 ✓）⇒ `tuple` 走快路 ✓，其余按**迭代协议**摊开 ✓（`iterable_items` 是
                //   **一处真相** ✓，且它返回的是**借用** ⇒ 每项先 `retain` ✓ —— 第 145 轮的教训 ✓）。
                let mut args: Vec<NonNull<Header>> = Vec::new();
                // **位置实参为空时参照传的是 `NULL`**（第 149 轮：`f(1, **kw)` ⇒ `LOAD f; LOAD_CONST 1;
                //   BUILD_MAP 1; …; CALL_FUNCTION_EX` ✓，其中实参那格是 `NULL` ✗ 不是空元组 ✓）
                // ⇒ 先认下这一种，再走后面的通用路 ✓。
                if argument_source == null {
                    // 空实参 ⇒ 什么也不用做 ✓（`args` 已是空表 ✓）
                } else if argument_type == instance.hot_type(HotId::Tuple).expect("tuple 已登记") {
                    // SAFETY: 类型身份已确认。
                    let arguments = unsafe { &*argument_source.as_ptr().cast::<TupleObject>() };
                    args.reserve(arguments.len());
                    for index in 0..arguments.len() {
                        let value = arguments.item(index).expect("下标在范围内");
                        // SAFETY: 元素由元组持有。
                        unsafe { instance.incref_object(value.as_ptr()) };
                        args.push(value);
                    }
                } else {
                    // **通用摊开**（round 58 重写）：`iterable_items` 现在**把异常原样上抛** ✓，
                    // 不再是"吞掉异常当提前结束"✗。三种结果：
                    // `Ok(Some(items))` ⇒ 直接收下这批**新引用** ✓；
                    // `Ok(None)` ⇒ 根本不是可迭代 ⇒ 参照的 `argument after * must be an iterable`
                    // （带被调对象名 ✓）；`Err(error)` ⇒ 用户 `__iter__`／生成器里抛的错**原样传播** ✓
                    // （`test_extcall` 的 `g(*(broken() for …))`／`g(*BrokenIterable1())` ⇒ `myerror` ✓）。
                    match instance.iterable_items(argument_source) {
                        Ok(Some(items)) => args = items,
                        Ok(None) => {
                            let argument_type_name = instance.type_name(argument_type).to_owned();
                            release(instance, callable);
                            release(instance, argument_source);
                            release(instance, keyword_source);
                            if let Some(bound) = bound_self {
                                release(instance, bound);
                            }
                            for item in args {
                                release(instance, item);
                            }
                            let callee = callee.unwrap_or_else(|| "?".to_owned());
                            return Err(instance.raise_builtin_error(
                                "TypeError",
                                &format!(
                                    "{callee} argument after * must be an iterable, not {argument_type_name}"
                                ),
                            ));
                        }
                        Err(error) => {
                            release(instance, callable);
                            release(instance, argument_source);
                            release(instance, keyword_source);
                            if let Some(bound) = bound_self {
                                release(instance, bound);
                            }
                            for item in args {
                                release(instance, item);
                            }
                            return Err(error);
                        }
                    }
                }
                release(instance, argument_source);

                let mut kwargs: Vec<(NonNull<Header>, NonNull<Header>)> = Vec::new();
                if keyword_source != null {
                    // SAFETY: 类型身份检查在下面。
                    let keyword_type = unsafe { keyword_source.as_ref() }.ty();
                    if keyword_type != instance.hot_type(HotId::Dict).expect("dict 已登记") {
                        for value in args {
                            release(instance, value);
                        }
                        release(instance, callable);
                        release(instance, keyword_source);
                        if let Some(bound) = bound_self {
                            release(instance, bound);
                        }
                        return Err(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "CALL_FUNCTION_EX 的关键字必须是 dict（编译器保证）",
                        });
                    }
                    // SAFETY: 类型身份已确认。
                    let mapping = unsafe { &*keyword_source.as_ptr().cast::<DictObject>() };
                    for (key, value) in mapping.entries() {
                        // SAFETY: 键值由字典持有。
                        unsafe {
                            instance.incref_object(key.as_ptr());
                            instance.incref_object(value.as_ptr());
                        }
                        kwargs.push((key, value));
                    }
                }
                release(instance, keyword_source);

                let result = call_from_bytecode(
                    instance,
                    frame.get(),
                    callable,
                    bound_self,
                    args.as_slice(),
                    kwargs,
                    opcode_number,
                );
                // **`bound_self` 是借用**（`call_callable` 契约）：本函数持有它那一份 ⇒ 调用完要还 ✓
                // （`P3-41` round 43：先前漏还 ⇒ `f(*args)`／装饰器形态每次漏一份 receiver ✓）。
                if let Some(self_object) = bound_self {
                    release(instance, self_object);
                }
                // **`callable` 是 CALL_FUNCTION_EX 从栈上弹出的"新引用"** ⇒ 调用后必须归还 ✓
                // （round 102 真 bug 修 ✗：先前**只在错误路径**归还、成功路径漏了 ⇒ 每次 `f(*args)` 漏一份
                //  **被调对象**：`A(*args)` 会漏类对象一份 ⇒ `test.support.check_free_after_iterating`
                //  里类对象 rc 永远回不到 1 ⇒ 类型/实例环不收 ⇒ `test_dict`/`test_list` 的
                //  `test_free_after_iterating` 恒红 ✓。返回错误时也在这里归还 ⇒ 不再泄漏 ✓）。
                release(instance, callable);
                frame.get().push(result?)?;
            }
        _ => unreachable!("step_calls_call_function_ex 只接收 CALL_FUNCTION_EX"),
    }
    Ok(Step::Continue)
}

/// `CALL_INTRINSIC_1` 的分派臂（从 `step_calls` 原样搬来）。
fn step_calls_call_intrinsic_1<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, oparg: usize, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
            "CALL_INTRINSIC_1" => {
                // 实测净 0（就地把 TOS 换掉）；oparg 是**内建表的编号**，按名字分派（`BC-50`）。
                let intrinsic = crate::opcode_metadata::INTRINSIC1_DESCS
                    .get(oparg)
                    .copied()
                    .unwrap_or("INTRINSIC_1_INVALID");
                match intrinsic {
                    "INTRINSIC_UNARY_POSITIVE" => {
                        // `+x`：本层只接整数／布尔（真协议 `__pos__` 随后补）——原地不动即可
                        let value = frame.get().peek(instance)?;
                        // SAFETY: value 在帧值栈上，存活。
                        let ty = unsafe { value.as_ref() }.ty();
                        // **`+bool` ⇒ `int`** ✓（round 47；参照 `+True` ⇒ `1`、`type` 是 `int` ✓）。
                        // 先前"原地不动" ✗ ⇒ `+False` 仍是 `False` ✓（`test_bool.test_math` 钉住 ✓）。
                        if ty == instance.singletons().bool_type() {
                            let value = frame.get().pop(instance)?;
                            let truth = instance
                                .bool_value(value)
                                .expect("类型刚确认是 bool");
                            release(instance, value);
                            let result = instance.new_int(i64::from(truth));
                            push(instance, frame.get(), result)?;
                            release(instance, result);
                            return Ok(Step::Continue);
                        }
                        // **浮点也要过**（第 318 轮）：`+1.5` 参照给 `1.5` ✓ —— 先前只接
                        // 整数／布尔 ✗ ⇒ `f(+1.5)` 报"只接线了整数／布尔" ✗。
                        if ty != instance.singletons().int_type()
                            && ty != instance.hot_type(HotId::Float).expect("float 已登记")
                        {
                            // **实例走 `__pos__`**（第 220 轮；`MS-19`：能力缺口必须修 ✓）：
                            // 参照对**没有** `__pos__` 的对象报
                            // `TypeError: bad operand type for unary +: 'C'` ✓；先前这里一律报
                            // "只接线了整数／布尔／浮点"（`Unsupported` ✗）—— 连错误面都对不上 ✗。
                            // 交给 `unary_public` 的同一条 dunder 路 ✓（第 219 轮已经铺好 ✓）。
                            let operand = frame.get().pop(instance)?;
                            let outcome = unary_public(instance, operand, "+", opcode_number);
                            release(instance, operand);
                            let result = outcome?;
                            push(instance, frame.get(), result)?;
                            release(instance, result);
                        }
                    }
                    "INTRINSIC_IMPORT_STAR" => {
                        // `from <模块> import *`：把模块的**公开**名字写进当前命名空间 ✓
                        // **参照口径**（第 413 轮，task-26 ✓）：模块有 `__all__` ⇒ **只**按它导（序列）✓；
                        // 没有 ⇒ 只取不以下划线开头的名字 ✓。
                        // 先前**只**走后者 ✗ ⇒ `from .subprocess import *` 把 `asyncio.subprocess` 里
                        // `import subprocess` 的**stdlib subprocess 模块**也搬进了 `asyncio` 的命名空间 ✗
                        // ⇒ `asyncio/__init__.py` 的 `base_events.__all__ + … + subprocess.__all__`
                        // 变成 **tuple + list** ✗ ⇒ `import asyncio` 一进门就 `TypeError` ✗。
                        // **不动栈**：参照里随后的 `POP_TOP` 才把模块弹掉 ✓（`IMPORT_STAR` 净 0 ✓）
                        let module = frame.get().peek(instance)?;
                        let namespace = frame.get().namespace().ok_or(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "`import *` 需要命名空间帧（模块／类体）",
                        })?;
                        let Some(attributes) = mounted_instance_dict(instance, module) else {
                            return Err(ExecError::Unsupported {
                                opcode: opcode_number,
                                what: "`import *` 的对象没有属性字典",
                            });
                        };
                        let mut names: Vec<String> = Vec::new();
                        let exported = instance.dict_get(attributes, "__all__");
                        let mut use_all = false;
                        if let Some(exported) = exported {
                            let exported_type = instance.type_of(exported);
                            let tuple_type = instance.hot_type(HotId::Tuple).expect("tuple 已登记");
                            let list_type = instance.hot_type(HotId::List).expect("list 已登记");
                            // **元组与列表分开取** ✗（第 413 轮）：先前把两种类型塞进同一个
                            // `if`，再**只**试 `tuple_items` ✗ ⇒ list 形态（`__all__ = ["x"]` ✓）
                            // 取不到 ⇒ 退回"全部公开名"✗（`from moda import *` 把 `y`／`os` 也搬进来 ✓）。
                            let exported_items: Option<Vec<NonNull<Header>>> = if exported_type == tuple_type {
                                instance.tuple_items(exported)
                            } else if exported_type == list_type {
                                instance.list_items(exported)
                            } else {
                                None
                            };
                            if let Some(items) = exported_items {
                                for item in items {
                                    match instance.text_of(item) {
                                        Some(text) => names.push(text.to_owned()),
                                        None => {
                                            let kind = instance.type_name(instance.type_of(item));
                                            return Err(instance.raise_builtin_error(
                                                "TypeError",
                                                &format!("__all__ must be str, not {kind}"),
                                            ));
                                        }
                                    }
                                }
                                use_all = true;
                            }
                        }
                        if !use_all {
                            // SAFETY: attributes 由模块对象持有，存活。
                            let entries =
                                unsafe { &*attributes.as_ptr().cast::<DictObject>() }.entries();
                            for (key, _) in entries {
                                let Some(name) = instance.text_of(key).map(|text| text.to_owned())
                                else {
                                    continue;
                                };
                                if name.starts_with('_') {
                                    continue;
                                }
                                names.push(name);
                            }
                        }
                        for name in names {
                            // **`__all__` 里的子模块**（round 103）：参照的 `_handle_fromlist`
                            // 在属性缺失且模块是**包**时会 `import 包.名字` ✓ —— 官方
                            // `test_pkg.test_6`（`__all__ = ['spam','ham','eggs']` 三个子模块 ✓）靠它 ✓；
                            // 先前直接 `AttributeError` ✗。
                            let mut found = instance.dict_get(attributes, &name);
                            if found.is_none() {
                                if let Some(module_name) =
                                    crate::executor::module_text(instance, module, "__name__")
                                {
                                    let is_package = instance
                                        .attribute_optional_discarding(module, "__path__")
                                        .is_some();
                                    if is_package {
                                        if let Some(modules) = instance.modules() {
                                            let full = format!("{module_name}.{name}");
                                            // **`load_module` 失败的那颗异常要还**（task-14 #f 同族，
                                            // 写域内顺带修）：这里的语义是"尝试导入子模块，失败就算了"
                                            // ✓ ⇒ 但 `.is_ok()` 把 `Err(Raised)` 整个丢掉 ⇒ 每失败
                                            // 一次漏一颗 `ModuleNotFoundError→traceback→帧` 链
                                            // （实测 `from pkg import *`（`__all__` 里有不存在的名字）
                                            // ×5000 ⇒ `tb_created−tb_freed` 净增 5000，直方图
                                            // `ModuleNotFoundError=5000`）。照 `discard_error` 口径还掉。
                                            match crate::executor::import::load_module(
                                                instance,
                                                modules,
                                                &full,
                                                opcode_number,
                                            ) {
                                                Ok(_) => {
                                                    found = instance.dict_get(attributes, &name);
                                                }
                                                Err(error) => {
                                                    crate::executor::runtime::discard_error(
                                                        instance, &error,
                                                    );
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            let Some(value) = found else {
                                let module_name =
                                    crate::executor::module_text(instance, module, "__name__")
                                        .unwrap_or_else(|| "?".to_owned());
                                return Err(instance.raise_builtin_error(
                                    "AttributeError",
                                    &format!("module '{module_name}' has no attribute '{name}'"),
                                ));
                            };
                            // **交一份新引用**：`dict_set` 会接管它（`OM-16` ✓）
                            // SAFETY: value 由模块的属性字典持有，存活。
                            unsafe { instance.incref_object(value.as_ptr()) };
                            instance.dict_set(namespace, &name, value);
                        }
                    }
                    "INTRINSIC_LIST_TO_TUPLE" => {
                        // `(*[1, 2],)`：把 TOS 的列表换成元组（元素各持一份引用）
                        let value = frame.get().pop(instance)?;
                        // SAFETY: value 是刚出栈的存活对象。
                        let ty = unsafe { value.as_ref() }.ty();
                        if ty != instance.hot_type(HotId::List).expect("list 已登记") {
                            release(instance, value);
                            return Err(ExecError::Unsupported {
                                opcode: opcode_number,
                                what: "INTRINSIC_LIST_TO_TUPLE 的操作数必须是 list",
                            });
                        }
                        // SAFETY: 类型身份已确认。
                        let list = unsafe { &*value.as_ptr().cast::<ListObject>() };
                        let items = list.items();
                        let mut moved: Vec<NonNull<Header>> = Vec::with_capacity(items.len());
                        for item in items {
                            // SAFETY: 元素由列表持有，这里各新增一份引用交给元组。
                            unsafe { instance.incref_object(item.as_ptr()) };
                            moved.push(item);
                        }
                        release(instance, value);
                        let tuple = instance.new_tuple(moved);
                        frame.get().push(tuple)?;
                    }
                    // **PEP 695 的三件** ✓（task-24 轮 1 ✓；轮 2 的编译器外壳就发它们 ✓）：
                    // - `INTRINSIC_TYPEVAR`（7）：栈顶是**名字串** ✓ ⇒ 换成 `_typing.TypeVar` 实例 ✓；
                    // - `INTRINSIC_SUBSCRIPT_GENERIC`（10）：栈顶是**类型参数元组** ✓ ⇒ 换成
                    //   `Generic[params]` 这个**基类**表达（复用已有 `GenericAlias` ✓ —— 它的
                    //   `__mro_entries__` 已接线 ✓ ⇒ 类会多一个 `typing.Generic` 基 ✓）；
                    // - `INTRINSIC_TYPEALIAS`（11）：**只注册编号** ✓（轮 2 落语义 ✓，如实报未接线 ✓）。
                    "INTRINSIC_TYPEVAR" => {
                        let name = frame.get().pop(instance)?;
                        let Some(typevar_type) = instance.hot_type(HotId::TypeVar) else {
                            release(instance, name);
                            return Err(ExecError::Unsupported {
                                opcode: opcode_number,
                                what: "INTRINSIC_TYPEVAR：`_typing.TypeVar` 还没登记",
                            });
                        };
                        let outcome = crate::builtin::typing::typevar_new(typevar_type, &[name], instance);
                        release(instance, name);
                        let value = outcome?;
                        push(instance, frame.get(), value)?;
                        release(instance, value);
                    }
                    "INTRINSIC_SUBSCRIPT_GENERIC" => {
                        let params = frame.get().pop(instance)?;
                        let generic = instance.hot_type(HotId::Generic)
                            .unwrap_or_else(|| instance.new_attribute_type("Generic"));
                        let base = instance.new_generic_alias(generic.cast(), params);
                        release(instance, params);
                        push(instance, frame.get(), base)?;
                        release(instance, base);
                    }
                    "INTRINSIC_TYPEALIAS" => {
                        // **`type X = …`**（task-24 收口 ③ ✓）：TOS 是三元组
                        // `(名字, 类型参数元组|None, 值 thunk)` ✓（参照 `dis` 实测 ✓）⇒ 造一个
                        // `TypeAliasType` 实例 ✓（`__value__` 惰性 ✓）。
                        let tuple = frame.get().pop(instance)?;
                        // SAFETY: tuple 是帧值栈上的存活对象。
                        let is_tuple = unsafe { tuple.as_ref() }.ty() == instance.hot_type(HotId::Tuple).expect("tuple 已登记");
                        if !is_tuple {
                            release(instance, tuple);
                            return Err(ExecError::Unsupported {
                                opcode: opcode_number,
                                what: "INTRINSIC_TYPEALIAS 的实参必须是三元组",
                            });
                        }
                        // SAFETY: 类型身份已确认。
                        let items = unsafe { &*tuple.as_ptr().cast::<TupleObject>() };
                        if items.len() != 3 {
                            release(instance, tuple);
                            return Err(ExecError::Unsupported {
                                opcode: opcode_number,
                                what: "INTRINSIC_TYPEALIAS 的三元组长度必须是 3",
                            });
                        }
                        // SAFETY: 三项由元组持有，存活（借用视图 ✓）。
                        let (Some(name), Some(params), Some(thunk)) =
                            (items.item(0), items.item(1), items.item(2))
                        else {
                            release(instance, tuple);
                            return Err(ExecError::Unsupported {
                                opcode: opcode_number,
                                what: "INTRINSIC_TYPEALIAS 的三元组取项失败",
                            });
                        };
                        let outcome =
                            crate::builtin::typing::typealias_from_parts(instance, name, params, thunk);
                        release(instance, tuple);
                        let alias = outcome?;
                        push(instance, frame.get(), alias)?;
                        release(instance, alias);
                    }
                    "INTRINSIC_STOPITERATION_ERROR" => {
                        // 生成器里漏出来的 `StopIteration` 要转成 `RuntimeError`
                        // （实测原话：`generator raised StopIteration`）——用于生成器异常表那条收尾路径。
                        let value = frame.get().peek(instance)?;
                        // SAFETY: value 在帧值栈上，存活。
                        let ty = unsafe { value.as_ref() }.ty();
                        let stop_iteration = instance.hot_type(HotId::StopIteration)
                            .expect("StopIteration 在异常层次里");
                        // **异步生成器**（round 245）：词是 `async generator raised StopIteration` ✗
                        //（`Lib/test/test_asyncgen.py` 的 exception_06 按参照原话断言 ✓）。
                        let is_async_generator = {
                            let flags = match frame.get().code() {
                                // SAFETY: code 由帧持有，存活。
                                Some(code) => unsafe { code.cast::<crate::CodeObject>().as_ref() }.flags(),
                                None => 0,
                            };
                            flags & 0x200 != 0
                        };
                        if instance.is_subtype(ty, stop_iteration) {
                            let original = frame.get().pop(instance)?;
                            let message = if is_async_generator {
                                "async generator raised StopIteration"
                            } else {
                                "generator raised StopIteration"
                            };
                            let exception = new_exception(
                                instance,
                                instance.hot_type(HotId::RuntimeError).expect("RuntimeError 已登记"),
                                message,
                            );
                            // **PEP 479 的包装要带走 cause／context** ✓（round 64）：参照的
                            // `RuntimeError` 把原 `StopIteration` 作为 `__cause__` 与
                            // `__context__`，并把 `__suppress_context__` 置真
                            //（`test_generator_stop.test_stopiteration_wrapping_context` ✓）。
                            // 这两个字段住在 `ExceptionObject` **载荷**里（getattr 也只读载荷 ✓）。
                            // 原异常要给**两份**引用（cause 与 context 各一份 ✓）+ 本函数自己那份
                            // = **3 份** ⇒ 先各加一份（两次 ✓）再在下面还自己那份 ✓。
                            unsafe {
                                instance.incref_object(original.as_ptr());
                                instance.incref_object(original.as_ptr());
                            }
                            let _ = crate::builtin_objects::ExceptionObject::set_cause_context_suppress(
                                instance,
                                exception,
                                Some(original),
                                Some(original),
                                true,
                            );
                            release(instance, original);
                            frame.get().push(exception)?;
                        }
                        // 不是 `StopIteration` 就原样留着（净 0）
                    }
                    "INTRINSIC_1_INVALID" => {
                        return Err(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "CALL_INTRINSIC_1 的 oparg 越界（表里没有这一号）",
                        });
                    }
                    other => {
                        return Err(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: other,
                        });
                    }
                }
            }
        _ => unreachable!("step_calls_call_intrinsic_1 只接收 CALL_INTRINSIC_1"),
    }
    Ok(Step::Continue)
}

/// `CALL_INTRINSIC_2` 的分派臂（从 `step_calls` 原样搬来）。
fn step_calls_call_intrinsic_2<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, oparg: usize, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
            "CALL_INTRINSIC_2" => {
                // **PEP 695 的第四件** ✓（task-24 轮 1 ✓）：`INTRINSIC_SET_FUNCTION_TYPE_PARAMS`
                // （oparg 4 ✓）—— 栈是 `(函数, 类型参数元组)` ✓ ⇒ 给函数挂 `__type_params__` ✓
                // 再把函数压回去 ✓（参照的 `def f[T]` 外壳正是这么收尾的 ✓）。
                let intrinsic = crate::opcode_metadata::INTRINSIC2_DESCS
                    .get(oparg)
                    .copied()
                    .unwrap_or("INTRINSIC_2_INVALID");
                match intrinsic {
                    "INTRINSIC_SET_FUNCTION_TYPE_PARAMS" => {
                        let params = frame.get().pop(instance)?;
                        let function = frame.get().pop(instance)?;
                        // 挂不上就**原样放过** ✓（轮 2 的外壳走的是函数对象 ✓）。
                        crate::executor::runtime::discard_exec_result(
                            instance,
                            instance.set_attribute_value(function, "__type_params__", params),
                        );
                        release(instance, params);
                        push(instance, frame.get(), function)?;
                        release(instance, function);
                    }
                    // **PEP 695 的 bound**（task-24 收口 ①）：栈 `(名字, thunk)` ⇒ 造 TypeVar 并挂惰性 bound ✓。
                    "INTRINSIC_TYPEVAR_WITH_BOUND" => {
                        let thunk = frame.get().pop(instance)?;
                        let name = frame.get().pop(instance)?;
                        let Some(typevar_type) = instance.hot_type(HotId::TypeVar) else {
                            release(instance, thunk);
                            release(instance, name);
                            return Err(ExecError::Unsupported {
                                opcode: opcode_number,
                                what: "INTRINSIC_TYPEVAR_WITH_BOUND：`_typing.TypeVar` 还没登记",
                            });
                        };
                        let outcome = crate::builtin::typing::typevar_with_bound(
                            instance, typevar_type, name, thunk,
                        );
                        release(instance, thunk);
                        release(instance, name);
                        let value = outcome?;
                        push(instance, frame.get(), value)?;
                        release(instance, value);
                    }
                    // **PEP 695 的 default**（同上）：栈 `(类型参数, thunk)` ⇒ 挂惰性 default，
                    // 并把那个类型参数原样交回 ✓（参照紧跟 `COPY 1` ✓）。
                    "INTRINSIC_SET_TYPEPARAM_DEFAULT" => {
                        let thunk = frame.get().pop(instance)?;
                        let typevar = frame.get().pop(instance)?;
                        let outcome =
                            crate::builtin::typing::typevar_set_default(instance, typevar, thunk);
                        release(instance, thunk);
                        let value = outcome?;
                        release(instance, typevar);
                        push(instance, frame.get(), value)?;
                        release(instance, value);
                    }
                    other => {
                        return Err(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: other,
                        });
                    }
                }
            }
        _ => unreachable!("step_calls_call_intrinsic_2 只接收 CALL_INTRINSIC_2"),
    }
    Ok(Step::Continue)
}

/// `LOAD_BUILD_CLASS` 的分派臂（从 `step_calls` 原样搬来）。
fn step_calls_load_build_class<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
            "LOAD_BUILD_CLASS" => {
                // 实测：`LOAD_BUILD_CLASS; PUSH_NULL; LOAD_CONST <类体>; MAKE_FUNCTION; …`
                let Some(build_class) = instance.build_class() else {
                    return Err(ExecError::Unsupported {
                        opcode: opcode_number,
                        what: "本实例没有 __build_class__（引导期未建？）",
                    });
                };
                push(instance, frame.get(), build_class)?;
            }
        _ => unreachable!("step_calls_load_build_class 只接收 LOAD_BUILD_CLASS"),
    }
    Ok(Step::Continue)
}

/// `LOAD_SPECIAL` 的分派臂（从 `step_calls` 原样搬来）。
fn step_calls_load_special<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, oparg: usize, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
            "LOAD_SPECIAL" => {
                // **`with` 协议的第一步**（3.14 的发射骨架实测）：
                //   `LOAD_FAST_BORROW ctx; COPY; LOAD_SPECIAL __exit__; SWAP 2; SWAP 3;
                //    LOAD_SPECIAL __enter__; CALL 0; …`
                // 净栈效应 **+1**：**弹出对象、压入 (可调用, self)**，`self` 在 TOS
                // ——`CALL` 一贯的栈形状是 `[可调用, NULL|self, 实参…]`（`PUSH_NULL` 排在可调用
                // **之后**），所以这里必须"可调用在下、self 在上"，紧随其后的 `CALL` 才取得对
                // （`__exit__` 那一份留在栈上，给正常出口与异常出口各用一次）。
                let name = crate::opcode::get_special_method_names()
                    .get(oparg as usize)
                    .ok_or(ExecError::Unsupported {
                        opcode: opcode_number,
                        what: "LOAD_SPECIAL 的下标不在特殊方法表里",
                    })?;
                let object = frame.get().pop(instance)?;
                match attribute_lookup(instance, object, name) {
                    Ok(Attribute::Method { function, this }) => {
                        // 两者都是**借用**：压栈会各自 incref
                        push(instance, frame.get(), function)?;
                        push(instance, frame.get(), this)?;
                        release(instance, object);
                    }
                    Ok(Attribute::Value(value)) => {
                        push(instance, frame.get(), value)?;
                        push(instance, frame.get(), object)?;
                        release(instance, object);
                    }
                    Ok(Attribute::Owned(value)) => {
                        push(instance, frame.get(), value)?;
                        push(instance, frame.get(), object)?;
                        release(instance, object);
                        release(instance, value);
                    }
                    Err(error) => {
                        release(instance, object);
                        return Err(error);
                    }
                }
            }
        _ => unreachable!("step_calls_load_special 只接收 LOAD_SPECIAL"),
    }
    Ok(Step::Continue)
}

/// `PUSH_NULL` 的分派臂（从 `step_calls` 原样搬来）。
fn step_calls_push_null<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
            "PUSH_NULL" => {
                // CALL 的"没有 self"槽位（参照实现在栈上放 NULL 指针，这里放内部哨兵）
                push(instance, frame.get(), instance.singletons().null())?;
            }
        _ => unreachable!("step_calls_push_null 只接收 PUSH_NULL"),
    }
    Ok(Step::Continue)
}

/// `MAKE_FUNCTION` 的分派臂（从 `step_calls` 原样搬来）。
fn step_calls_make_function<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
            "MAKE_FUNCTION" => {
                // 实测：MAKE_FUNCTION **只**吃 code 对象；默认值随后由 SET_FUNCTION_ATTRIBUTE 挂
                let code_header = frame.get().pop(instance)?;
                // SAFETY: code_header 是本实例的存活对象（由常量表持有）。
                let code_type_ok = unsafe { code_header.as_ref() }.ty();
                let code_object_type = instance.hot_type(HotId::CodeObject)
                    .map(|ty| ty)
                    .unwrap_or_else(|| instance.hot_type(HotId::Object).expect("object 已登记"));
                if code_type_ok != code_object_type {
                    release(instance, code_header);
                    return Err(ExecError::Unsupported {
                        opcode: opcode_number,
                        what: "MAKE_FUNCTION 只接受 code object（闭包与注解随后补）",
                    });
                }
                // **`__globals__`**：函数"记住"定义处的全局映射（`BC-57` 的 `LOAD_GLOBAL` 要它）。
                // 模块体没有单独的一层 ⇒ 取命名空间（`effective_globals`）。
                let captured = frame.get().effective_globals();
                if let Some(mapping) = captured {
                    // SAFETY: 映射由帧持有，函数要自己那份。
                    unsafe { instance.incref_object(mapping.as_ptr()) };
                }
                let object = instance.alloc(FunctionObject::new(
                    instance.hot_type(HotId::Function).expect("function 已登记"),
                    code_header,
                    Vec::new(),
                    None,
                    RefCell::new(captured),
                    RefCell::new(Vec::new()),
                    RefCell::new(None),
            core::cell::RefCell::new(None)));
                frame.get().push(object.into_raw().cast::<Header>())?;
            }
        _ => unreachable!("step_calls_make_function 只接收 MAKE_FUNCTION"),
    }
    Ok(Step::Continue)
}

/// `SET_FUNCTION_ATTRIBUTE` 的分派臂（从 `step_calls` 原样搬来）。
fn step_calls_set_function_attribute<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, oparg: usize, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
            "SET_FUNCTION_ATTRIBUTE" => {
                // 实测：栈是 [属性值, 函数]，**函数在 TOS**；挂完把函数留在栈上
                let function = frame.get().pop(instance)?;
                let attribute = frame.get().pop(instance)?;
                // SAFETY: function 是帧值栈上的存活对象。
                if unsafe { function.as_ref() }.ty() != instance.hot_type(HotId::Function).expect("function 已登记") {
                    release(instance, attribute);
                    release(instance, function);
                    return Err(ExecError::Unsupported {
                        opcode: opcode_number,
                        what: "SET_FUNCTION_ATTRIBUTE 只接线了函数对象",
                    });
                }
                // SAFETY: 类型身份已确认。
                let object = unsafe { &mut *function.as_ptr().cast::<FunctionObject>() };
                match oparg {
                    1 => {
                        // defaults：一个 tuple（实测）
                        let items = sequence_items(instance, attribute, opcode_number);
                        release(instance, attribute);
                        object.set_defaults(items?);
                    }
                    2 => {
                        // kwdefaults：一个 dict（实测）
                        if unsafe { attribute.as_ref() }.ty() != instance.hot_type(HotId::Dict).expect("dict 已登记") {
                            release(instance, attribute);
                            release(instance, function);
                            return Err(ExecError::Unsupported {
                                opcode: opcode_number,
                                what: "kwdefaults 必须是 dict",
                            });
                        }
                        if let Some(old) = object.set_kwdefaults(Some(attribute)) {
                            release(instance, old);
                        }
                    }
                    16 => {
                        // **bit4 `annotate`**（3.14 的延迟注解协议，`SPEC-bytecode.md` 的属性位表）：
                        // 值是那个"按 `format` 产出注解字典"的**可调用对象**，挂在函数上
                        if let Some(old) = object.set_annotate(Some(attribute)) {
                            release(instance, old);
                        }
                    }
                    8 => {
                        // **bit3 `closure`**：值是 **cell 元组**（`BUILD_TUPLE n` 造的），
                        // 建帧时装进自由槽（`SPEC-bytecode.md` 的属性位表）
                        let items = sequence_items(instance, attribute, opcode_number);
                        release(instance, attribute);
                        match items {
                            Ok(items) => {
                                for value in object.set_closure(items) {
                                    release(instance, value);
                                }
                            }
                            Err(error) => {
                                release(instance, function);
                                return Err(error);
                            }
                        }
                    }
                    _ => {
                        release(instance, attribute);
                        release(instance, function);
                        return Err(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "SET_FUNCTION_ATTRIBUTE 只接线了 defaults(1)／kwdefaults(2)／closure(8)／annotate(16)",
                        });
                    }
                }
                frame.get().push(function)?;
            }
        _ => unreachable!("step_calls_set_function_attribute 只接收 SET_FUNCTION_ATTRIBUTE"),
    }
    Ok(Step::Continue)
}

/// `CALL | CALL_KW` 的分派臂（从 `step_calls` 原样搬来）。
fn step_calls_call<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, oparg: usize, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
            "CALL" | "CALL_KW" => {
                // 实测：`[可调用, NULL|self, 位置实参…]`；`CALL_KW` 另把**关键字名元组**放在 TOS
                let names = if name == "CALL_KW" {
                    Some(frame.get().pop(instance)?)
                } else {
                    None
                };
                let keyword_count = match names {
                    Some(names) => {
                        // SAFETY: names 是帧值栈上的存活对象。
                        if unsafe { names.as_ref() }.ty() != instance.hot_type(HotId::Tuple).expect("tuple 已登记") {
                            release(instance, names);
                            return Err(ExecError::Unsupported {
                                opcode: opcode_number,
                                what: "CALL_KW 的关键字名表必须是 tuple",
                            });
                        }
                        // SAFETY: 类型身份已确认。
                        unsafe { &*names.as_ptr().cast::<TupleObject>() }.len()
                    }
                    None => 0,
                };

                let mut keywords = Vec::with_capacity(keyword_count);
                for _ in 0..keyword_count {
                    keywords.push(frame.get().pop(instance)?);
                }
                keywords.reverse();

                let positional_count = oparg.saturating_sub(keyword_count);
                // 少参数且无 kwargs：栈上数组收参，避免每层递归 `Vec` 堆分配（fib／sumr 热路径）。
                const FAST_ARGS: usize = 2;
                let mut fast_buf = [instance.singletons().null(); FAST_ARGS];
                // 慢路径的堆缓冲；快路径留空（不读）。
                let mut args_vec: Vec<NonNull<Header>> = Vec::new();
                let args_slice: &[NonNull<Header>];
                if keyword_count == 0 && positional_count <= FAST_ARGS {
                    for i in 0..positional_count {
                        fast_buf[positional_count - 1 - i] = frame.get().pop(instance)?;
                    }
                    args_slice = &fast_buf[..positional_count];
                } else {
                    args_vec.reserve(positional_count);
                    for _ in 0..positional_count {
                        args_vec.push(frame.get().pop(instance)?);
                    }
                    args_vec.reverse();
                    args_slice = args_vec.as_slice();
                }

                let self_or_null = frame.get().pop(instance)?;
                let callable = frame.get().pop(instance)?;

                let bound_self = if self_or_null == instance.singletons().null() {
                    release(instance, self_or_null);
                    None
                } else {
                    Some(self_or_null)
                };

                let mut kwargs = Vec::with_capacity(keyword_count);
                if let Some(names) = names {
                    // SAFETY: 上面确认过它是 tuple。
                    let table = unsafe { &*names.as_ptr().cast::<TupleObject>() };
                    for (index, value) in keywords.into_iter().enumerate() {
                        let key = match table.item(index) {
                            Some(key) => key,
                            None => {
                                release(instance, value);
                                release(instance, names);
                                release(instance, callable);
                                for &value in args_slice {
                                    release(instance, value);
                                }
                                if let Some(self_object) = bound_self {
                                    release(instance, self_object);
                                }
                                for (key, value) in kwargs {
                                    release(instance, key);
                                    release(instance, value);
                                }
                                return Err(ExecError::Unsupported {
                                    opcode: opcode_number,
                                    what: "CALL_KW 的关键字个数与名表长度不符",
                                });
                            }
                        };
                        // SAFETY: key 由元组持有，存活。
                        unsafe { instance.incref_object(key.as_ptr()) };
                        kwargs.push((key, value));
                    }
                    release(instance, names);
                }

                // **装饰器形态的 `self_or_null` 槽**：只对 `method` 并入位置实参表。
                let mut bound_self = bound_self;
                let mut method_args_storage: Vec<NonNull<Header>> = Vec::new();
                let call_args: &[NonNull<Header>] = if let Some(self_object) = bound_self {
                    // SAFETY: callable 是帧值栈上的存活对象。
                    if unsafe { callable.as_ref() }.ty()
                        == instance.hot_type(HotId::Method).expect("method 已登记")
                    {
                        method_args_storage.reserve(args_slice.len() + 1);
                        method_args_storage.push(self_object);
                        method_args_storage.extend_from_slice(args_slice);
                        bound_self = None;
                        method_args_storage.as_slice()
                    } else {
                        args_slice
                    }
                } else {
                    args_slice
                };
                let result = call_from_bytecode(
                    instance,
                    frame.get(),
                    callable,
                    bound_self,
                    call_args,
                    kwargs,
                    opcode_number,
                );
                release(instance, callable);
                // **`bound_self` 是借用**（`call_callable` 的契约：调用方持有）⇒ 这一格由
                // 帧值栈 push 时 retain 过，调用完必须还 ✓（`P3-41` round 43 修 ✗：先前漏还
                // ⇒ `a.m()` 每调一次 `a` 的 refcount +1，`test_weakref` 的 70000 个键值全留在堆上 ✓）。
                if let Some(self_object) = bound_self {
                    release(instance, self_object);
                }
                // **返回值是"新引用"** ✓：`Frame::push` 是"接管"语义 ⇒ 直接交，不能再经
                // `push(instance, …)`（那会 `own()` 再 retain 一次 ⇒ **每调用漏一份返回值引用** ✗；
                // `P3-41` round 43 实测：`f(a)` 返回 `a` 时 `a` 的 refcount 每次 +1 ✓）。
                frame.get().push(result?)?;
            }
        _ => unreachable!("step_calls_call 只接收 CALL | CALL_KW"),
    }
    Ok(Step::Continue)
}
