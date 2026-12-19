// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 本文件是 `builtin_objects` 的 `containers` 域：容器载荷与方法面（`tuple`／`list`／`set`／`dict`／`deque`）。
//!
//! 从单文件 `builtin_objects.rs` **原样搬来**（纯移动，逐行一致）；父模块 `pub use` 再导出
//! ⇒ `crate::builtin_objects::…` 的旧路径不变。外部的 `use` 清单在 `super::prelude`。

#[cfg(test)]
mod tests {
    use super::*;

    /// 一个**不保留实参**的原生函数（测试用：返回 `None` 的新引用）。
    ///
    /// # Safety
    ///
    /// 遵守 `NativeFn` 契约（借用视图 ＋ 新引用返回值）。
    unsafe fn passthrough_native(
        instance: &Instance,
        _bound: Option<NonNull<Header>>,
        _args: &[NonNull<Header>],
        _kwargs: &[(NonNull<Header>, NonNull<Header>)],
    ) -> Result<NonNull<Header>, crate::ExecError> {
        // SAFETY: 单例由实例持有。
        Ok(instance.retain(instance.singletons().none()))
    }

    fn make_native(instance: &Instance) -> NonNull<Header> {
        let function_type = instance
            .hot_type(crate::HotId::BuiltinFunctionOrMethod)
            .expect("builtin_function_or_method 已登记");
        instance
            .alloc(BuiltinFunctionObject::new(
                function_type,
                "b3_target",
                core::cell::Cell::new(passthrough_native),
            ))
            .into_raw()
            .cast::<Header>()
    }

    /// **B3-3 回归锁**：`dunder_call_native`（`f.__call__(...)` 的落点）的实参／关键字
    /// 走 `TransferredCallArgs` ⇒ 调用后计数回到原值 ✓。
    #[test]
    fn dunder_call_native_restores_argument_refcounts() {
        let instance = crate::instance::Instance::new();
        let callable = make_native(&instance);
        let positional = instance.new_str("pos");
        let key = instance.new_str("k");
        let value = instance.new_str("v");
        // SAFETY: 三个对象都由本测试持有。
        let before_positional = unsafe { (&*positional.as_ptr()).refcount() };
        let before_key = unsafe { (&*key.as_ptr()).refcount() };
        let before_value = unsafe { (&*value.as_ptr()).refcount() };
        let args = [callable, positional, value];
        let kwargs = [(key, value)];
        // SAFETY: 实参在调用期间存活（本测试持有）。
        let result = dunder_call_native(&instance, None, &args, &kwargs)
            .expect("dunder_call_native 应成功");
        // SAFETY: 调用来回后对象仍由本测试持有。
        assert_eq!(
            unsafe { (&*positional.as_ptr()).refcount() },
            before_positional,
            "位置实参被多放／少放 ✗"
        );
        assert_eq!(unsafe { (&*key.as_ptr()).refcount() }, before_key, "kwargs 键被多放／少放 ✗");
        assert_eq!(
            unsafe { (&*value.as_ptr()).refcount() },
            before_value,
            "kwargs 值被多放／少放 ✗"
        );
        instance.release(result);
        instance.release(callable);
        instance.release(positional);
        instance.release(key);
        instance.release(value);
    }
}
use crate::HotId;
use super::prelude::*;
use super::*;

mod getattr;
pub(crate) use getattr::*;
pub use getattr::{dict_getattr, TupleObject, ListObject, SetObject, DequeObject, DictObject};
mod dict_deque;
pub(crate) use dict_deque::*;
