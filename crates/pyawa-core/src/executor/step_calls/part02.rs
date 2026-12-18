// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// `CALL_INTRINSIC_2` 的分派臂（从 `step_calls` 原样搬来）。
pub(crate) fn step_calls_call_intrinsic_2<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, oparg: usize, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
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
pub(crate) fn step_calls_load_build_class<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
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
pub(crate) fn step_calls_load_special<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, oparg: usize, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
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
pub(crate) fn step_calls_push_null<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, name: &str) -> Result<Step<'a>, ExecError> {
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
pub(crate) fn step_calls_make_function<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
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
pub(crate) fn step_calls_set_function_attribute<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, oparg: usize, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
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
pub(crate) fn step_calls_call<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, oparg: usize, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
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
