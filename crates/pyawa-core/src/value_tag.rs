// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 值栈标签字（B Phase1）：热路径内联 `None`／`True`／`False`／小整数，避免 refcount。
//!
//! **OM-38／OM-39**：只内联单例表覆盖的值；区间外整数仍走对象指针，保证 `is` 语义。
//! 表示不跨 ABI。指针槽低 3 位为 0（堆对象 8 字节对齐）。

use core::ptr::NonNull;

use crate::header::Header;
use crate::instance::Instance;
use crate::singleton::{SMALL_INT_MAX, SMALL_INT_MIN};

const TAG_MASK: usize = 0b111;
const TAG_PTR: usize = 0;
const TAG_NONE: usize = 1;
const TAG_TRUE: usize = 2;
const TAG_FALSE: usize = 3;
const TAG_INT: usize = 4;

/// 值栈槽：`Copy`；指针变体持有一份对象引用，标签变体无引用。
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct TaggedValue(usize);

impl TaggedValue {
    /// 对象指针槽（调用方交出一份**已有**所有权引用）。
    #[inline]
    pub fn from_ptr(ptr: NonNull<Header>) -> Self {
        let bits = ptr.as_ptr() as usize;
        debug_assert_eq!(bits & TAG_MASK, 0, "堆对象指针须 8 字节对齐");
        Self(bits)
    }

    /// `None` 标签。
    #[inline]
    pub fn none() -> Self {
        Self(TAG_NONE)
    }

    /// `True`／`False` 标签。
    #[inline]
    pub fn bool(value: bool) -> Self {
        Self(if value { TAG_TRUE } else { TAG_FALSE })
    }

    /// 小整数标签（`OM-39`：仅 `SMALL_INT_MIN..=SMALL_INT_MAX`）。
    #[inline]
    pub fn small_int(value: i64) -> Self {
        debug_assert!(
            (SMALL_INT_MIN..=SMALL_INT_MAX).contains(&value),
            "OM-39：区间外整数禁止内联"
        );
        Self((((value as isize) as usize) << 3) | TAG_INT)
    }

    /// 若 `value` 落在小整数区间则造标签，否则 `None`。
    #[inline]
    pub fn try_small_int(value: i64) -> Option<Self> {
        if (SMALL_INT_MIN..=SMALL_INT_MAX).contains(&value) {
            Some(Self::small_int(value))
        } else {
            None
        }
    }

    /// 低位标签。
    #[inline]
    fn tag(self) -> usize {
        self.0 & TAG_MASK
    }

    /// 是否为对象指针槽。
    #[inline]
    pub fn is_ptr(self) -> bool {
        self.tag() == TAG_PTR
    }

    /// 指针槽的裸指针（标签槽为 `None`）。
    #[inline]
    pub fn as_ptr(self) -> Option<NonNull<Header>> {
        if self.is_ptr() {
            NonNull::new(self.0 as *mut Header)
        } else {
            None
        }
    }

    /// 小整数载荷。
    #[inline]
    pub fn as_small_int(self) -> Option<i64> {
        if self.tag() == TAG_INT {
            Some(((self.0 as isize) >> 3) as i64)
        } else {
            None
        }
    }

    /// 是否为 `None` 标签。
    #[inline]
    pub fn is_none_tag(self) -> bool {
        self.tag() == TAG_NONE
    }

    /// 布尔标签值。
    #[inline]
    pub fn as_bool_tag(self) -> Option<bool> {
        match self.tag() {
            TAG_TRUE => Some(true),
            TAG_FALSE => Some(false),
            _ => None,
        }
    }

    /// 读出整数：小整数标签直接返回；指针槽则按 `int` 精确类型解。
    #[inline]
    pub fn int_value(self, instance: &Instance) -> Option<i64> {
        if let Some(value) = self.as_small_int() {
            return Some(value);
        }
        let ptr = self.as_ptr()?;
        if instance.type_of(ptr) != instance.singletons().int_type() {
            return None;
        }
        instance.int_value(ptr)
    }

    /// 物化为**新的**所有权指针（标签 → retain 单例／`new_int`；指针槽原样交出）。
    #[inline]
    pub fn into_owned_ptr(self, instance: &Instance) -> NonNull<Header> {
        match self.tag() {
            TAG_PTR => NonNull::new(self.0 as *mut Header).expect("值栈指针槽非空"),
            TAG_NONE => {
                let raw = instance.singletons().none();
                // SAFETY: 单例由实例持有。
                unsafe { instance.incref_object(raw.as_ptr()) };
                raw
            }
            TAG_TRUE => {
                let raw = instance.singletons().boolean(true);
                unsafe { instance.incref_object(raw.as_ptr()) };
                raw
            }
            TAG_FALSE => {
                let raw = instance.singletons().boolean(false);
                unsafe { instance.incref_object(raw.as_ptr()) };
                raw
            }
            TAG_INT => {
                let value = ((self.0 as isize) >> 3) as i64;
                instance.new_int(value)
            }
            _ => unreachable!("未知值栈标签"),
        }
    }

    /// 借用视角的身份指针（标签映射到单例**不** incref；供 `is`／类型探测）。
    #[inline]
    pub fn identity_ptr(self, instance: &Instance) -> Option<NonNull<Header>> {
        match self.tag() {
            TAG_PTR => NonNull::new(self.0 as *mut Header),
            TAG_NONE => Some(instance.singletons().none()),
            TAG_TRUE => Some(instance.singletons().boolean(true)),
            TAG_FALSE => Some(instance.singletons().boolean(false)),
            TAG_INT => {
                let value = ((self.0 as isize) >> 3) as i64;
                instance.singletons().small_int(value)
            }
            _ => None,
        }
    }

    /// 释放本槽所有权（仅指针槽 `release`；标签无操作）。
    #[inline]
    pub fn drop_owned(self, instance: &Instance) {
        if let Some(ptr) = self.as_ptr() {
            // SAFETY: 指针槽持有一份引用。
            unsafe { instance.release_object(ptr.as_ptr()) };
        }
    }

    /// 把**借用**对象折成标签（不碰引用计数）；非单例返回 `None`。
    #[inline]
    pub fn try_tag_borrowed(instance: &Instance, raw: NonNull<Header>) -> Option<Self> {
        let singles = instance.singletons();
        if raw == singles.none() {
            return Some(Self::none());
        }
        if raw == singles.boolean(true) {
            return Some(Self::bool(true));
        }
        if raw == singles.boolean(false) {
            return Some(Self::bool(false));
        }
        if instance.type_of(raw) == singles.int_type() {
            if let Some(value) = instance.int_value(raw) {
                return Self::try_small_int(value);
            }
        }
        None
    }
}

impl core::fmt::Debug for TaggedValue {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self.tag() {
            TAG_PTR => write!(formatter, "Ptr({:p})", self.0 as *const ()),
            TAG_NONE => write!(formatter, "None"),
            TAG_TRUE => write!(formatter, "True"),
            TAG_FALSE => write!(formatter, "False"),
            TAG_INT => write!(
                formatter,
                "Int({})",
                ((self.0 as isize) >> 3) as i64
            ),
            other => write!(formatter, "Tagged({other})"),
        }
    }
}
