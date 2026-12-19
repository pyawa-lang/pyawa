// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `_hashlib` 模块（round 20，task-44/AP）：**最小诚实面**——md5／sha1／sha256。
//!
//! 本轮只实现这三种算法，**纯 Rust、不引任何新依赖**；其余 OpenSSL 算法块／KDF 一律
//! **如实未实现**（`NotImplementedError`／缺失，不假数据）。
//!
//! ## 形状（照参照 3.14.4 实测）
//! - 三个构造器：`openssl_md5`／`openssl_sha1`／`openssl_sha256`（0/1 个位置实参 `data`，
//!   关键字 `usedforsecurity=` **接受并忽略**——本层没有 FIPS 安全策略）；
//! - `_hashlib.new(name, data=b'', **kwargs)`：名字不区分大小写；不认识的算法报
//!   `ValueError: unsupported hash type <名>`（`hashlib.new` 据此回退并给出同一文案）；
//! - `openssl_md_meth_names`：只列**真有的**三种（参照是 frozenset 且含 OpenSSL 全部算法，
//!   **如实偏差**；本层用 set 以配合 `hashlib.py` 的 `algorithms_available.union(...)`；`set.union` 已收进 core ✓）；
//! - `pbkdf2_hmac`／`scrypt`：名字在、真调用 ⇒ `NotImplementedError`（KDF 未接，不假数据）。
//!
//! ## 哈希对象（`HASH` 类型，三种算法共用——照参照 `type(_hashlib.openssl_md5())` 同型）
//! `.update(data)`／`.digest()`／`.hexdigest()`／`.copy()`／`.name`／`.digest_size`／`.block_size`；
//! `data` 收 `bytes`／`bytearray`（其它 buffer 类型如实 `TypeError: object supporting the buffer API
//! required`；`str` 照参照 `Strings must be encoded before hashing`）。
//!
//! **如实偏差** ✗：① `type(h).__name__` 是 `HASH` 但 `__module__` 不是 `_hashlib`（类型构造面；
//! 不冒充 module 归属）；② `repr(h)` 是本层通用对象形（参照 `<md5 _hashlib.HASH object @ 0x…>`）；
//! ③ 内部状态作为实例属性 `_algorithm`／`_words`／`_buffer`／`_total` 可见（参照里没有这些属性；
//! `dir()`／`getattr` 会看到 —— 如实登记，不做隐藏）；④ 长度计数用 `i64`（> 2^63 字节的输入
//! 不现实，超出部分未定义）。

use core::cell::RefCell;
use core::ptr::NonNull;
use pyawa_core::{AttributeObject, ExecError, Header, Instance, NativeFn};

mod part01;
pub(crate) use part01::*;
pub use part01::{NAME, DOC, BLAKE2_NAME};
mod part02;
pub use part02::{build_blake2, build};
