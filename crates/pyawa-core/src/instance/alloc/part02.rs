// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Instance {
    /// **W4b-4**：`rc==1`、精确 int、非单例区间、`Small(old)` 时原地改载荷。
    pub(crate) fn mutate_int_in_place(
        &self,
        object: NonNull<Header>,
        old: i64,
        new: i64,
    ) -> bool {
        if !self.int_in_place_ready(object, old, new) {
            return false;
        }
        // **W4b-5**：先预约计数（不触发 GC），再写；到达阈值就返回 false，让调用方走
        // 普通分配并在原分配点触发回收。
        if !self.reserve_allocations(1) {
            return false;
        }
        self.write_int_in_place(object, new);
        true
    }

    /// **W4b-5**：分配计数已由调用方 [`Instance::reserve_allocations`] 预约过的原地写。
    pub(crate) fn mutate_int_in_place_reserved(
        &self,
        object: NonNull<Header>,
        old: i64,
        new: i64,
    ) -> bool {
        if !self.int_in_place_ready(object, old, new) {
            return false;
        }
        self.write_int_in_place(object, new);
        true
    }

    /// 原地写的**全部前提**（不含计数）：精确 int、非单例新值、rc==1、旧载荷 `Small(old)`。
    pub(crate) fn int_in_place_ready(&self, object: NonNull<Header>, old: i64, new: i64) -> bool {
        if (crate::singleton::SMALL_INT_MIN..=crate::singleton::SMALL_INT_MAX).contains(&new) {
            return false;
        }
        let ty = unsafe { object.as_ref() }.ty();
        if ty != self.singletons().int_type() {
            return false;
        }
        if unsafe { object.as_ref() }.refcount() != 1 {
            return false;
        }
        // SAFETY: 类型刚确认。
        let int = unsafe { &*object.as_ptr().cast::<crate::builtin_objects::IntObject>() };
        int.small_value() == Some(old)
    }

    /// 写载荷。调用方必须已确认 [`Instance::int_in_place_ready`]，且对象地址在写期间不变。
    pub(crate) fn  write_int_in_place(&self, object: NonNull<Header>, new: i64) {
        // SAFETY: 前提由调用方保证；只改载荷，不动头部/活表/地址。
        unsafe {
            (&mut *object.as_ptr().cast::<crate::builtin_objects::IntObject>()).set_small_value(new);
        }
    }
}
