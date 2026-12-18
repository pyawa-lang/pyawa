// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
//! 两个 JIT 后端共用的**结果映射**：机器码／JS 交回的 `int` 载荷 → [`Value`]。
//!
//! 口径与解释器 `RETURN_VALUE` 一致（`OM-39`：单例覆盖到的值走内联，其余造新对象）。
//! 落点放在这里而不是各自后端里，是为了让「同样的载荷必须给同样的 `Value`」只有一处实现。

use pyawa_core::{Instance, PyRef, Value, SMALL_INT_MAX, SMALL_INT_MIN};

/// `int` 结果：区间内用单例，区间外造对象。
pub(crate) fn small_or_object<'a>(instance: &'a Instance, value: i64) -> Value<'a> {
    if (SMALL_INT_MIN..=SMALL_INT_MAX).contains(&value) {
        Value::small_int(value)
    } else {
        // SAFETY: `new_int` 交出的是一份新引用，`PyRef::from_raw` 接手它。
        Value::Object(unsafe { PyRef::from_raw(instance.new_int(value), instance) })
    }
}
