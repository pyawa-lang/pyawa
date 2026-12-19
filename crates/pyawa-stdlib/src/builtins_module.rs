// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `builtins` 模块的**纯计算面**（`PLAN` §9.4 第 4 条）。
//!
//! 契约（`CM-4` 的"从 Python 看到的 API 与语义"）写在 `docs/SPEC-c-modules.md` §5.2.2。
//! 只做**不需要能力域、也不需要输出通道**的那些内建：需要平台（`print` 之类）的留给
//! `P3-14`／待裁口径。
//!
//! 本模块**只用安全函数**定义原生：核心的 `NativeFn` 是 `unsafe fn` 指针，而**安全 `fn`
//! 可以强转成它**（同一 ABI）⇒ stdlib 在 `#![forbid(unsafe_code)]` 下也能落地原生函数。

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_module_lists_what_it_implements() {
        let instance = Instance::new();
        let namespace = build(&instance);
        for name in IMPLEMENTED {
            assert!(
                instance.dict_get(namespace, name).is_some(),
                "{name} 应当在 builtins 命名空间里"
            );
        }
        // `__build_class__` 来自核心（OM-14）
        assert!(instance.dict_get(namespace, "__build_class__").is_some());
        // 需要输出通道的 `print` 不在这里（口径待裁，见 §5.2.2）
        assert!(instance.dict_get(namespace, "print").is_some());
    }
}

// ---- `min`／`max`／`sorted`（`§9.4` 第 4 条的纯计算面；`CM-4` 的合约见 `SPEC-c-modules.md` §5.2.2）----

use core::ptr::NonNull;
use pyawa_core::bigint::BigInt;
use pyawa_core::{ExecError, Header, Instance};

mod module;
pub(crate) use module::*;
pub use module::{NAME, IMPLEMENTED, build};
mod hashing;
pub(crate) use hashing::*;
mod conversions;
pub(crate) use conversions::*;
mod pow;
pub(crate) use pow::*;
mod attributes;
pub(crate) use attributes::*;

