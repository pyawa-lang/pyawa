// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pyawa 能力域接口的形状：宿主实现的 vtable／trait。
//!
//! 接口形状归属 `docs/SPEC-capabilities.md`（`CP-`），见本 crate 的 `README.md`。

#![forbid(unsafe_code)]

pub mod clock;
pub mod event;
pub mod fs;
pub mod net;

/// **能力域个数**（`CP-1`：与 `DESIGN.md` §7.3 的十域一一对应；顺序照 `SPEC-capabilities.md` §4 的表）。
///
/// 一处真相：域编号表在**本 crate**（形状层）；`pyawa-abi` 侧那份 `capability::*` 是同一张表的
/// 注册接口投影（`AB-33`），两边**顺序必须一致** ✓。
pub const DOMAIN_COUNT: usize = 10;

/// `fs` 域的编号（`SPEC-capabilities.md` §4 表里排第一 ✓）。
pub const DOMAIN_FS: usize = 0;

/// `clock` 域的编号（`SPEC-capabilities.md` §4 表里排第四 ⇒ 下标 3 ✓；对应 C 层模块 `time` ✓）。
pub const DOMAIN_CLOCK: usize = 3;

/// `net` 域的编号（`SPEC-capabilities.md` §4 表里排第二 ⇒ 下标 1 ✓；对应 C 层模块 `_socket`／`select` ✓）。
///
/// 与 `pyawa-abi::capability::PA_DOMAIN_NET`（`= 1`）**必须一致**（同一张表的注册投影，`AB-33`）。
pub const DOMAIN_NET: usize = 1;

/// `event` 域的编号（`SPEC-capabilities.md` §4 表里第十个 ⇒ 下标 9；`ADR-005`）。
pub const DOMAIN_EVENT: usize = 9;
