// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **`generator` 族** —— 从 `builtin_objects.rs` **原样搬来** ✓（纯移动 ✓、零逻辑改动 ✓）。
//!
//! * 派发表 `generator_method_native` **不搬** ✓（族之间的粘合层 ✓）；
//! * 仍在原处的被引用项：`async_generator_anext_native`、`async_generator_asend_native`、`exception_instance`、`resume_with_sent`、`stop_iteration`、`thrown_exception` ✓；
//! * `use` 块照抄原文件 ✓（`cargo fix` 随后删多余的 ✓），缺失项由自愈循环补 ✓。

use crate::HotId;
use core::cell::Cell;
use crate::builtin_objects::{BuiltinFunctionObject, ExceptionObject, GeneratorObject, MethodObject, NativeFn};
use crate::executor::ExecError;
use core::ptr::NonNull;
use crate::header::Header;
use crate::instance::Instance;
use crate::builtin_objects::{async_generator_aclose_native, async_generator_anext_native, async_generator_asend_native, async_generator_athrow_native, exception_instance, resume_with_sent, thrown_exception};


pub unsafe fn generator_getattr(
    ptr: *mut Header,
    name: &str,
    instance: &Instance,
) -> Option<NonNull<Header>> {
    // **协程不是迭代器**（实测它没有 `__next__`，也没有 `__iter__`）；生成器两者都有。
    // SAFETY: ptr 是本类型的存活对象（槽位契约）。
    let is_generator = unsafe {
        instance
            .type_name(instance.type_of(NonNull::new_unchecked(ptr)))
            == "generator"
    };
    // SAFETY: ptr 是本类型的存活对象（槽位契约）。
    let owner = unsafe { NonNull::new_unchecked(ptr) };
    let type_name = instance.type_name(instance.type_of(owner));
    if type_name == "async_generator" {
        match name {
            // `__aiter__()` 返回自己（实测异步生成器就是它自己的 async iterator）
            "__aiter__" => {
                // SAFETY: ptr 由槽位契约保证存活，这里新增一份交给调用方。
                unsafe { instance.incref_object(ptr) };
                return Some(owner);
            }
            // `__anext__()` 交出 awaitable（我们的 `AsendObject`）；`asend(v)` 同形、带值；
            // `aclose()`／`athrow(e)` 也走这一层（round 233：mode 不同 ✓）。
            "__anext__" | "asend" | "aclose" | "athrow" => {
                let method_type = instance.hot_type(HotId::BuiltinFunctionOrMethod)
                    .expect("引导期已登记");
                let (handler, method_name): (NativeFn, &'static str) = match name {
                    "asend" => (async_generator_asend_native, "asend"),
                    "aclose" => (async_generator_aclose_native, "aclose"),
                    "athrow" => (async_generator_athrow_native, "athrow"),
                    _ => (async_generator_anext_native, "async_generator"),
                };
                let native = instance.alloc(BuiltinFunctionObject::new(
                    method_type,
                    method_name,
                    Cell::new(handler),
                ));
                let native_raw = native.into_raw().cast::<Header>();
                // SAFETY: ptr 由槽位契约保证存活，方法对象要自己那份 self。
                unsafe { instance.incref_object(ptr) };
                let bound = instance.alloc(MethodObject::new(
                    instance.hot_type(HotId::Method).expect("method 已登记"),
                    native_raw,
                    owner,
                ));
                return Some(bound.into_raw().cast::<Header>());
            }
            _ => {}
        }
    }
    // **生成器的 getset 属性面**（round 60）：参照的 `gi_frame`／`gi_running`／`gi_code`／
    // `gi_suspended`／`gi_yieldfrom` 是类型上的 getset 描述符 ⇒ `dir(g)` 里也看得到 ✓。
    // 本层没有 getset 描述符 ⇒ 在**属性通道**里直接给值 ✓（`dir` 另行补名，见 `dir_new`）。
    if is_generator {
        // SAFETY: ptr 由槽位契约保证存活。
        let object = unsafe { &*ptr.cast::<GeneratorObject>() };
        match name {
            "gi_running" => {
                let raw = instance.singletons().boolean(object.running());
                return Some(instance.retain(raw));
            }
            "gi_frame" => {
                if object.finished() {
                    return Some(instance.retain(instance.singletons().none()));
                }
                let frame = object.frame();
                // SAFETY: 帧由生成器持有，这里新增一份交给调用方。
                unsafe { instance.incref_object(frame.as_ptr()) };
                return Some(frame);
            }
            "gi_code" => {
                let frame = object.frame();
                // SAFETY: 帧由生成器持有，存活。
                let code = unsafe { &*frame.as_ptr().cast::<crate::Frame>() }.code();
                return match code {
                    Some(code) => {
                        // SAFETY: code 由帧持有，这里新增一份交给调用方。
                        unsafe { instance.incref_object(code.as_ptr()) };
                        Some(code)
                    }
                    None => Some(instance.retain(instance.singletons().none())),
                };
            }
            "gi_suspended" => {
                // 挂起 = "已经开始且还没跑完"（与参照实测口径一致 ✓）。
                let suspended = object.started() && !object.finished();
                let raw = instance.singletons().boolean(suspended);
                return Some(instance.retain(raw));
            }
            "gi_yieldfrom" => {
                // `yield from` 的当前委托对象：本层没有单独记录 ⇒ 如实给 `None` ✓。
                return Some(instance.retain(instance.singletons().none()));
            }
            _ => {}
        }
    }
    let handler: NativeFn = match name {
        "send" => generator_send_native,
        "__next__" if is_generator => generator_next_native,
        "throw" => generator_throw_native,
        "close" => generator_close_native,
        _ => return None,
    };
    let method_type = instance.hot_type(HotId::BuiltinFunctionOrMethod)
        .expect("引导期已登记");
    // 方法对象要自己持有函数与 self 各一份引用
    // **方法名照参照**（round 96）：先前一律叫 `generator` ✗ ⇒ `repr`／`__name__` 与 `__doc__` 都分不开
    // `send`／`throw`／`close`／`__next__` ✓（`test_genexps` 的 doctest 要看 `__next__.__doc__` ✓）。
    let method_name: &'static str = match name {
        "__next__" => "__next__",
        "send" => "send",
        "throw" => "throw",
        "close" => "close",
        _ => "generator",
    };
    let native = instance.alloc(BuiltinFunctionObject::new(method_type, method_name, Cell::new(handler)));
    let native_raw = native.into_raw().cast::<Header>();
    // SAFETY: ptr 是本类型的存活对象（槽位契约）。
    unsafe { instance.incref_object(ptr) };
    let bound = instance.alloc(MethodObject::new(
        instance.hot_type(HotId::Method).expect("method 已登记"),
        native_raw,
        // SAFETY: ptr 由槽位契约保证非空（是本类型的存活对象）。
        unsafe { NonNull::new_unchecked(ptr) },
    ));
    Some(bound.into_raw().cast::<Header>())
}

/// `send(value)`：把值送进生成器，返回**下一个让出值**；跑完则抛 `StopIteration(返回值)`。
pub(crate) unsafe fn generator_send_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let generator = bound.expect("send 是绑定方法，必须有 self");
    if !kwargs.is_empty() {
        return Err(ExecError::Unsupported {
            opcode: 0,
            what: "生成器的 send 不接受关键字实参（参照实现同）",
        });
    }
    let sent = args.first().copied();
    // SAFETY: 本函数本身是槽位回调，调用方保证 generator 存活。
    unsafe { resume_with_sent(instance, generator, sent) }
}

/// `__next__()`：等价于 `send(None)`。
pub(crate) unsafe fn generator_next_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let generator = bound.expect("__next__ 是绑定方法，必须有 self");
    if !args.is_empty() || !kwargs.is_empty() {
        return Err(ExecError::Unsupported {
            opcode: 0,
            what: "生成器的 __next__ 不接受实参",
        });
    }
    // SAFETY: 同上。
    unsafe { resume_with_sent(instance, generator, None) }
}

/// `throw(类型[, 值[, traceback]])`：把异常**抛在挂起点**。
///
/// 实测口径：生成器**已经跑完**或**从未启动**时，异常抛在**调用处**（不进去）；类会自动实例化
/// （`throw(ValueError, 'msg')` ⇒ `ValueError: msg`）；实例再带值 ⇒
/// `TypeError: instance exception may not have a separate value`；实参超过 3 个 ⇒
/// `TypeError: throw expected at most 3 arguments, got N`；不是异常 ⇒ 见
/// [`thrown_exception`] 里那条实测消息。
pub(crate) unsafe fn generator_throw_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let generator = bound.expect("throw 是绑定方法，必须有 self");
    if !kwargs.is_empty() {
        return Err(ExecError::Unsupported {
            opcode: 0,
            what: "生成器的 throw 不接受关键字实参",
        });
    }
    if args.is_empty() {
        return Err(crate::executor::runtime::raise_builtin(
            instance,
            "TypeError",
            "throw expected at least 1 argument, got 0",
        ));
    }
    if args.len() > 3 {
        return Err(crate::executor::runtime::raise_builtin(
            instance,
            "TypeError",
            &format!("throw expected at most 3 arguments, got {}", args.len()),
        ));
    }
    let exception = thrown_exception(instance, args[0], args.get(1).copied())?;
    // SAFETY: 槽位契约保证这是本实例里存活的生成器。
    let object = unsafe { &*generator.as_ptr().cast::<GeneratorObject>() };
    if object.finished() || !object.started() {
        // 还没进去（或已经结束）⇒ 抛在调用处
        return Err(ExecError::Raised {
            exception: crate::raise_guard::RaiseRef::from_owned(instance, exception),
        });
    }
    // **A-2b**：正在执行的生成器不能 throw（参照 `gen_throw`：`ValueError: generator already
    // executing`，在**调用处**抛、不碰生成器状态）。也必须挡在链路由之前：执行中的帧
    // `suspended_yield_from` 可能还是上次挂起时的残值，沿链走会误路由（实测：内层生成器里
    // 对自己 `throw` ⇒ 无守卫时会把异常重入自己的帧）。
    if object.running() {
        // SAFETY: exception 是本函数持有的新引用。
        unsafe { instance.release_object(exception.as_ptr()) };
        return Err(crate::executor::runtime::raise_builtin(
            instance,
            "ValueError",
            "generator already executing",
        ));
    }
    // **A-2b**：挂起于 `yield from` 且确实有被委托生成器 ⇒ 沿委托链把异常送到最内层。
    // 先建一次链（RAII 持有每层引用），predicate 与 route 共用它，不再各走一遍。
    let chain = match crate::executor::yield_from_chain(instance, generator) {
        Ok(chain) => chain,
        Err(error) => {
            // SAFETY: 出错路径也要归还本函数那份异常引用。
            unsafe { instance.release_object(exception.as_ptr()) };
            return Err(error);
        }
    };
    let outcome = if chain.len() > 1 {
        crate::executor::generator_throw_through_yield_from(
            instance,
            &chain,
            generator,
            exception,
        )
    } else {
        crate::executor::resume_generator_with_raise(instance, generator, exception)
    };
    // SAFETY: `thrown_exception` 交来的是**新引用**，`resume_*`／链路由只借用（内部自会 incref）；
    // 用完由本函数归还（先前漏还 ⇒ 每次 `throw` 漏一份实例引用）。
    unsafe { instance.release_object(exception.as_ptr()) };
    let outcome = outcome?;
    match outcome {
        crate::executor::GeneratorOutcome::Yielded(value) => Ok(value),
        crate::executor::GeneratorOutcome::Returned(value) => {
            Err(crate::builtin_objects::stop_iteration(instance, Some(value)))
        }
    }
}

/// `close()`：往生成器里抛 `GeneratorExit`。实测口径——
/// 已经跑完或从未启动 ⇒ `None`（**不跑函数体**）；被关闭时又让出 ⇒
/// `RuntimeError: generator ignored GeneratorExit`；正常收尾/捕获后返回 ⇒ 交回**返回值**
/// （所以 `return 99` 的生成器 `close()` 得 `99`，普通情况是 `None`）；
/// 抛出别的异常 ⇒ 照原样往外抛。
pub(crate) unsafe fn generator_close_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let generator = bound.expect("close 是绑定方法，必须有 self");
    if !args.is_empty() || !kwargs.is_empty() {
        return Err(ExecError::Unsupported {
            opcode: 0,
            what: "生成器的 close 不接受实参",
        });
    }
    let none = || instance.new_none();
    // SAFETY: 同上。
    let object = unsafe { &*generator.as_ptr().cast::<GeneratorObject>() };
    if object.finished() || !object.started() {
        object.mark_finished();
        return Ok(none());
    }
    // **A-2b**：正在执行的生成器不能 close（参照 `gen_close`：`ValueError: generator already
    // executing`，在调用处抛）。与 `throw` 同理，必须挡在链路由之前（执行中的帧状态不可信）。
    if object.running() {
        return Err(crate::executor::runtime::raise_builtin(
            instance,
            "ValueError",
            "generator already executing",
        ));
    }
    // **A-2b**：挂起于 `yield from` 且确实有被委托生成器 ⇒ 关闭**整条链**（最内层先收
    // `GeneratorExit`，再逐层向外；显式循环，不吃原生栈）。
    // 链只建一次（RAII 持有每层引用；`len == 1` 时落到下面的普通路径）。
    let chain = crate::executor::yield_from_chain(instance, generator)?;
    if chain.len() > 1 {
        return match crate::executor::generator_close_through_yield_from(instance, &chain)? {
            crate::executor::GeneratorOutcome::Returned(value) => Ok(value),
            crate::executor::GeneratorOutcome::Yielded(value) => {
                // SAFETY: 路由层已把"关闭中让出"转成 RuntimeError；这里只是防御性兜底。
                unsafe { instance.release_object(value.as_ptr()) };
                Err(crate::executor::runtime::raise_builtin(
                    instance,
                    "RuntimeError",
                    "generator ignored GeneratorExit",
                ))
            }
        };
    }
    object.mark_finished();
    let exit = exception_instance(instance, "GeneratorExit", Vec::new());
    let outcome = crate::executor::resume_generator_with_raise(instance, generator, exit);
    // SAFETY: `exit` 是本函数持有的新引用；`resume_generator_with_raise` 只借用（内部 incref
    // 一份交给帧，帧清理时归还）⇒ 本函数这份用完要还（先前漏还 ⇒ 每次 `close` 漏一个
    // `GeneratorExit` 实例）。
    unsafe { instance.release_object(exit.as_ptr()) };
    match outcome {
        Ok(crate::executor::GeneratorOutcome::Yielded(value)) => {
            // 让出的值交回一份引用（异常要抛出去，值用不上了）
            // SAFETY: value 是新引用。
            unsafe { instance.release_object(value.as_ptr()) };
            Err(crate::executor::runtime::raise_builtin(
                instance,
                "RuntimeError",
                "generator ignored GeneratorExit",
            ))
        }
        Ok(crate::executor::GeneratorOutcome::Returned(value)) => Ok(value),
        Err(ExecError::Raised { exception }) => {
            // SAFETY: exception 是存活对象。
            let ty = unsafe { exception.get().as_ref() }.ty();
            let generator_exit = instance.hot_type(HotId::GeneratorExit)
                .expect("异常层次在引导期已登记");
            if instance.is_subtype(ty, generator_exit) {
                // **A-2b**：改走 `RaiseRef::discard()`（release `Err` 那份＋必要时清 `pending`
                // 槽，幂等）—— 先前手写 `release_object(exception.get())` 之后 `RaiseRef` 的
                // `Drop` 还会再还一次 ⇒ **双重释放**（`close()` 无 `except` 时实测 core dump）。
                exception.discard();
                Ok(none())
            } else if instance.type_name(ty) == "StopIteration" {
                // 生成器内部抛 `StopIteration` ⇒ `close` 交出它的返回值（有就取第一个实参）
                // SAFETY: 类型身份已确认。
                let exception_object = unsafe { &*exception.get().as_ptr().cast::<ExceptionObject>() };
                let value = exception_object.args().first().copied();
                match value {
                    Some(value) => {
                        // SAFETY: 值由异常对象持有，这里新增一份交给调用方。
                        unsafe { instance.incref_object(value.as_ptr()) };
                        // 同上一臂：用 `discard()`（幂等），手写 release ＋ `Drop` 会双重释放。
                        exception.discard();
                        Ok(value)
                    }
                    None => {
                        exception.discard();
                        Ok(none())
                    }
                }
            } else {
                Err(ExecError::Raised { exception })
            }
        }
        Err(other) => Err(other),
    }
}

/// `OM-40`：列出生成器持有的引用。
pub(crate) unsafe fn generator_traverse(ptr: *mut Header, visit: &mut dyn FnMut(*mut Header)) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<GeneratorObject>() };
    visit(object.frame().as_ptr());
}

/// `OM-40`／`OM-20` ②：交出帧。
pub(crate) unsafe fn generator_clear(ptr: *mut Header, instance: &Instance) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<GeneratorObject>() };
    let frame = object.frame();
    // **round 315**：先断开帧→生成器的借用反引用，再释放帧；这样 generator↔frame
    // 不再是强引用环（生成器丢弃时帧/局部变量立即回账）。
    // SAFETY: frame 由生成器持有，存活。
    unsafe { &*frame.as_ptr().cast::<crate::Frame>() }.set_generator_borrowed(None);
    // SAFETY: 该引用由本对象持有。
    unsafe { instance.release_object(frame.as_ptr()) };
}

/// 生成器的 `repr`：`<generator object gen at 0x…>`（实测）。
pub unsafe fn generator_repr(ptr: *mut Header, instance: &Instance) -> Result<String, ExecError> {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    unsafe { generator_repr_named(ptr, instance, "generator") }
}

/// 生成器／协程共用的 `repr`：词不同（实测 `<generator object f at 0x…>`／`<coroutine object f at 0x…>`）。
pub(crate) unsafe fn generator_repr_named(
    ptr: *mut Header,
    _instance: &Instance,
    word: &str,
) -> Result<String, ExecError> {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<GeneratorObject>() };
    let frame = object.frame();
    // SAFETY: 帧由生成器持有，存活。
    let frame_ref = unsafe { &*frame.as_ptr().cast::<crate::Frame>() };
    let name = match frame_ref.code() {
        // SAFETY: code 由帧持有，存活。
        Some(code) => unsafe { code.cast::<crate::CodeObject>().as_ref() }.name(),
        None => "?",
    };
    Ok(format!("<{word} object {name} at {ptr:p}>"))
}
