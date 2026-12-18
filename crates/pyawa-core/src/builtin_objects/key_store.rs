// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! **A-4 P5a-2a**：`sorted`／`list.sort`／`min`／`max` 的 key 阶段安全原语。
//!
//! `KeyStore` 由 core 持有（items/keys 引用、reverse、`list.sort` 的 list 引用与
//! key 前 length/version 基线）。stdlib 只拿 opaque 类型调 [`KeyStore::sort_indices`] 等
//! 安全方法，不接触 items/keys 的 `NonNull`，也不需要 `unsafe`。
//!
//! **所有权**：构造函数收下 items/keys/list 的**新引用**；所有消费方法（`into_list_permuted`／
//! `writeback_permuted`／`extreme`）无论成功失败都归还它们；`Drop` 不可用（要 `&Instance`），
//! 挂起路径由 `NativePlan::Key` 的 `release` 负责清账。

#[cfg(test)]
mod tests {
    use super::*;

    fn ints(instance: &Instance, values: &[i64]) -> Vec<NonNull<Header>> {
        values.iter().map(|value| instance.new_int(*value)).collect()
    }

    fn list_ints(instance: &Instance, object: NonNull<Header>) -> Vec<i64> {
        // SAFETY: 测试里 object 确认是 list。
        let list = unsafe { &*object.as_ptr().cast::<crate::builtin_objects::containers::ListObject>() };
        list.items()
            .iter()
            .map(|item| instance.int_value(*item).expect("int"))
            .collect()
    }

    #[test]
    fn sort_permute_and_extreme_use_keys() {
        let instance = Instance::new();
        let store = KeyStore::new(
            ints(&instance, &[3, 1, 2]),
            ints(&instance, &[30, 10, 20]),
            false,
            None,
        );
        let perm = store.sort_indices(&instance).expect("sort");
        assert_eq!(perm, vec![1, 2, 0]);
        let list = store.into_list_permuted(&instance, &perm).expect("list");
        assert_eq!(list_ints(&instance, list), vec![1, 2, 3]);
        instance.release(list);

        let store = KeyStore::new(
            ints(&instance, &[3, 1, 2]),
            ints(&instance, &[30, 10, 20]),
            false,
            None,
        );
        let best = store.extreme(&instance, false).expect("min");
        assert_eq!(instance.int_value(best), Some(1));
        instance.release(best);
    }

    #[test]
    fn writeback_detects_version_and_keeps_list() {
        let instance = Instance::new();
        let items = ints(&instance, &[3, 1, 2]);
        let list = instance.new_list(items.iter().map(|item| instance.retain(*item)).collect());
        // SAFETY: list 刚造好。
        let object = unsafe { &*list.as_ptr().cast::<crate::builtin_objects::containers::ListObject>() };
        let keys = ints(&instance, &[30, 10, 20]);
        let store = KeyStore::new(items, keys, false, Some((instance.retain(list), object.len(), object.version())));
        let perm = store.sort_indices(&instance).expect("sort");
        store.writeback_permuted(&instance, &perm).expect("writeback");
        assert_eq!(list_ints(&instance, list), vec![1, 2, 3]);
        instance.release(list);

        // 版本检测：append+pop 净零也要报 ValueError。
        let items = ints(&instance, &[2, 1]);
        let list = instance.new_list(items.iter().map(|item| instance.retain(*item)).collect());
        // SAFETY: list 刚造好。
        let object = unsafe { &*list.as_ptr().cast::<crate::builtin_objects::containers::ListObject>() };
        let store = KeyStore::new(items, ints(&instance, &[20, 10]), false, Some((instance.retain(list), object.len(), object.version())));
        object.append(instance.new_int(9));
        object.pop_last();
        assert!(store.check_list_version(&instance).is_err());
        store.release(&instance);
        instance.release(list);
    }
}

#[cfg(test)]
mod sort_state_tests {
    use super::*;

    fn ints(instance: &Instance, values: &[i64]) -> Vec<NonNull<Header>> {
        values.iter().map(|value| instance.new_int(*value)).collect()
    }

    #[test]
    fn stable_merge_keeps_equal_order() {
        let instance = Instance::new();
        let keys = ints(&instance, &[1, 1, 0, 1, 0]);
        let mut state = Some(SortState::new(keys, false));
        let indices = loop {
            match advance_sort(&instance, state.take().expect("state"), None).expect("sort") {
                SortStep::Done(indices) => break indices,
                SortStep::NeedChild { .. } => panic!("int keys 不应要求脚本 __lt__"),
            }
        };
        // 稳定：值 0 的原下标 2、4；值 1 的原下标 0、1、3。
        assert_eq!(indices, vec![2, 4, 0, 1, 3]);
    }

    #[test]
    fn empty_and_single_are_trivial() {
        let instance = Instance::new();
        for values in [vec![], vec![7]] {
            let keys = ints(&instance, &values);
            let state = SortState::new(keys, false);
            match advance_sort(&instance, state, None).expect("sort") {
                SortStep::Done(indices) => assert_eq!(indices, (0..values.len()).collect::<Vec<_>>()),
                SortStep::NeedChild { .. } => panic!("不应要求子帧"),
            }
        }
    }
}

use core::cmp::Ordering;
use crate::instance::Instance;
use core::ptr::NonNull;
use crate::Header;

mod part01;
pub(crate) use part01::*;
pub use part01::{KeyStore, KeyContinuation, keyed, SortEpilogue};
mod part02;
pub(crate) use part02::*;
