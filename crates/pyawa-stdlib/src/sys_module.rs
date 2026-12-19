// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `sys` 模块（**不依赖能力域**的那部分；契约 `docs/SPEC-c-modules.md` §5.2.3）。
//!
//! 要点：
//!
//! - **`CX-13`**：`implementation.name` **必须**报 `pyawa`——谎报 `cpython` 会让库去加载
//!   **不存在**的 C 扩展，而库自带的纯 Python 回退路径才是"生态可用"能成立的原因
//! - **语言版本 vs 实现版本**（`DESIGN.md` §9 的"实现观测面"）：`version_info`／`hexversion`
//!   报**语言级别**（对拍参照 3.14.4 ⇒ `(3, 14, 4, 'final', 0)`），供库做特性检测；
//!   身份由 `implementation` 承载（`name`／`cache_tag`／`version`）
//! - 本段只做**不依赖能力域、输出通道与 import 机制**的属性；`stdout` 一族（`_io` ⇒ `fs` 域）、
//!   路径一族（`prefix`／`executable`）、importlib 一族（`meta_path`）与绑定未定实现参数的
//!   `*_info`（哈希／整数表示）都不在其中
//! - **审计机制未实现**：没有 hook 注册通道（`sys.addaudithook` 未实现，`sys._audit` 一类也没有）
//!   ⇒ `audit(event, *args)` 在合法调用下恒为**真语义 no-op**（`None`）；**不是**"审计已实现"
//!   （有 hook 可注册时，参照会回调 hook——本层没有那条路径；`P3-29` 侦察 B2）
//!
//! 本模块**不碰**平台（`CX-4`：stdlib 在静态扫描范围内 ⇒ `#![forbid(unsafe_code)]`）：
//! 字节序用 `cfg!(target_endian)`，不调任何平台接口。

use core::cell::RefCell;
use core::ptr::NonNull;
use pyawa_core::{AttributeObject, ExecError, Header, Instance};

mod variables;
pub(crate) use variables::*;
pub use variables::{set_argv, set_path, NAME, DOC, LANGUAGE_VERSION, IMPLEMENTATION_VERSION, IMPLEMENTATION_NAME, cache_tag, version_string, hexversion, byteorder, multiarch};
mod module;
pub use module::{build};
