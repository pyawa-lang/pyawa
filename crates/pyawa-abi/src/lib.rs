// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pyawa 稳定 C ABI：栈式线格式、不透明句柄、`catch_unwind` 边界。
//!
//! 函数清单归属 `docs/SPEC-c-abi.md`（`AB-`），见本 crate 的 `README.md`。
//!
//! 本 crate 是工作区内唯一预期需要 `unsafe` 的地方（FFI 边界）。
//!
//! # 本文件已落地的范围
//!
//! 只有**不依赖任何待裁口径**的那几件（`AB-19`／`AB-20` 的状态码、`AB-39`…`AB-45` 的版本策略、
//! `AB-43` 的**有界读取**、`AB-3`／`CX-11` 的 panic 边界，以及版本三件套
//! `pa_version`／`pa_abi_version`／`pa_abi_size`）。
//!
//! **实例生命周期**（`AB-55`／`AB-56`／`AB-57`）也已落地：`pa_create` 经**出参**交回实例
//! （创建那一刻还没有栈，`AB-49` 的"经栈"在此不适用）、ABI 不匹配时**仍交出诊断实例**
//! （只有 `pa_errmsg`／`pa_destroy` 可用）、`pa_destroy` **释放实例本身**。
//!
//! **尚未落地**：`§15` 的其余函数（执行／栈／值转换／宿主注册／能力注册），它们都还缺
//! 各自的下一步（栈线格式、签名元数据 `AB-51`…`AB-54` 等）。

pub mod export;
pub mod helpers;
pub mod host;
/// **`AB-69`** 的签名数据模型与边界检查（`pa_type_expr` 句柄版）。
mod host_signature;
/// **宿主平台 `errno` 数字表**（生成物；`CM-20`／`DESIGN.md` §9 第 20 条）。
///
/// **为什么在 ABI crate**（task-20 ✓）：`pa_create` 是**所有 ABI 宿主**（CLI／语料 harness／
/// C 程序）拿实例的唯一入口 ⇒ 平台常量要在**创建处**注入（一处真相 ✓）。表的依赖方向只能是
/// `pyawa-runtime → pyawa-abi`（反了会成环）⇒ 表下沉到本 crate；`pyawa-runtime` 只做转发/读取 ✓。
pub mod platform_errno;
pub mod safe;
pub mod stack;

/// `AB-19`：每个函数**必须**返回状态码；详细信息经实例查询，**禁止**用全局错误变量。
///
/// `AB-20`：既有取值**禁止**改变含义，新增**必须**追加到预留区（8…31）。
/// 这份表与 `docs/SPEC-c-abi.md` §15.2 逐项对应，改动前先动规格。
pub mod status {
    /// 成功。
    pub const PA_OK: i32 = 0;
    /// 脚本异常；信息经 `pa_errmsg` 取回（`AB-21`）。
    pub const PA_ERR_RUNTIME: i32 = 1;
    /// 编译期错误。
    pub const PA_ERR_SYNTAX: i32 = 2;
    /// 分配失败。
    pub const PA_ERR_MEMORY: i32 = 3;
    /// 被 `pa_interrupt` 中断（`AB-5`①）。
    pub const PA_ERR_INTERRUPT: i32 = 4;
    /// 该嵌入**未提供**所要求的能力槽位（`CP-5`）——**必须**与"已实现但拒绝"区分（`AB-22`）。
    pub const PA_ERR_NOTIMPLEMENTED: i32 = 5;
    /// 宿主用法错误（栈越界、类型不符、句柄失效等）。
    pub const PA_ERR_INVALID: i32 = 6;
    /// ABI 版本或尺寸不兼容（`AB-40`）。
    pub const PA_ERR_ABI: i32 = 7;
    /// 属性/方法派发回调的"**未处理**"（`AB-73`；VM 内部回退，不直接暴露给 guest）。
    pub const PA_ERR_NOTFOUND: i32 = 8;
    /// 预留区起点（`AB-20`：新增状态码**必须**落在 `9..=31`）。
    pub const PA_ERR_RESERVED_FIRST: i32 = 9;
    /// 协程让出（`AB-82`）。
    pub const PA_YIELDED: i32 = 10;
    /// 协程完成（`AB-83`）。
    pub const PA_COMPLETED: i32 = 11;
    /// 预留区终点。
    pub const PA_ERR_RESERVED_LAST: i32 = 31;
}

// ---- 版本策略（`AB-39`…`AB-45`）----

#[cfg(test)]
mod tests {
    use super::*;

    /// `AB-5`①：中断请求要真的落到**那个实例**上（`CX-3`：按实例存，不用全局）。
    #[test]
    fn interrupt_reaches_the_instance() {
        let host = pa_host {
            abi_size: size_of::<pa_host>(),
            abi_version: PA_ABI_VERSION,
            capabilities: core::ptr::null(),
        };
        let mut state: *mut pa_state = core::ptr::null_mut();
        // SAFETY: 两个指针都是本测试的局部变量。
        assert_eq!(unsafe { pa_create(&host, &mut state) }, status::PA_OK);
        // SAFETY: state 由 pa_create 交回且尚未销毁；测试里直接看内部字段。
        let state_ref = unsafe { &*state };
        assert!(!state_ref.instance.interrupted(), "刚创建时不该是中断态");
        // SAFETY: 同上。
        assert_eq!(unsafe { pa_interrupt(state) }, status::PA_OK);
        // SAFETY: 同上。
        assert!(unsafe { &*state }.instance.interrupted(), "中断状态在该实例上");
        // 另一个实例不受影响（CX-3）
        let mut other: *mut pa_state = core::ptr::null_mut();
        // SAFETY: 同上。
        assert_eq!(unsafe { pa_create(&host, &mut other) }, status::PA_OK);
        // SAFETY: 同上。
        assert!(!unsafe { &*other }.instance.interrupted());
        // SAFETY: 两个都尚未销毁。
        unsafe {
            pa_destroy(state);
            pa_destroy(other);
        }
    }
}

// ---- 虚拟栈与值转换（§15.3 的一组；栈规则见 `stack.rs` 引的 `AB-9`…`AB-13`）----

/// 能力域的切片与异步分类（形状引 `docs/SPEC-capabilities.md` 的 `CP-`）。
pub mod capability {
    /// 域个数（`CP-1`：与 `DESIGN.md` §7.3 的十域一一对应）。
    pub const DOMAIN_COUNT: usize = 10;

    /// 域编号（取值由实现定，写进 `pa.h`；顺序照 `SPEC-capabilities.md` §4 的表）。
    pub const PA_DOMAIN_FS: i32 = 0;
    /// `net`。
    pub const PA_DOMAIN_NET: i32 = 1;
    /// `proc`。
    pub const PA_DOMAIN_PROC: i32 = 2;
    /// `clock`。
    pub const PA_DOMAIN_CLOCK: i32 = 3;
    /// `random`。
    pub const PA_DOMAIN_RANDOM: i32 = 4;
    /// `env`。
    pub const PA_DOMAIN_ENV: i32 = 5;
    /// `tty`。
    pub const PA_DOMAIN_TTY: i32 = 6;
    /// `locale`。
    pub const PA_DOMAIN_LOCALE: i32 = 7;
    /// `ipc`。
    pub const PA_DOMAIN_IPC: i32 = 8;
    /// `event`（`ADR-005`；S3 追加）。
    pub const PA_DOMAIN_EVENT: i32 = 9;

    /// 域名字（诊断用）。
    pub const NAMES: [&str; DOMAIN_COUNT] = [
        "fs", "net", "proc", "clock", "random", "env", "tty", "locale", "ipc", "event",
    ];

    /// **`CP-25`／`CP-37`**：异步分类只有二值——可异步化。
    pub const PA_ASYNC_OK: i32 = 0;
    /// 不可异步化。
    pub const PA_ASYNC_NO: i32 = 1;

    /// 把 C 侧编号翻成下标。
    pub fn index_of(domain: i32) -> Option<usize> {
        (0..DOMAIN_COUNT as i32)
            .contains(&domain)
            .then_some(domain as usize)
    }
}

use core::ffi::{c_char, c_void};
use core::mem::size_of;
use core::ptr::NonNull;
use std::ffi::CString;
use std::panic::{catch_unwind, AssertUnwindSafe};
use pyawa_core::compile::{
    compile_with_host_functions, instantiate, CheckTier, CompileError, HostFunctionSignature,
    Mode,
};
use pyawa_core::{
    AttributeObject, DictObject, ExecError, FloatObject, Frame, Header, Instance, IntObject,
    ListObject, StrObject,
};
use stack::{tag_of, truthy, VirtualStack};

macro_rules! state_or {
    ($state:expr) => {{
        let Some(state) = (unsafe { $state.as_mut() }) else {
            return status::PA_ERR_INVALID;
        };
        if state.diagnostic {
            return status::PA_ERR_ABI;
        }
        state
    }};
}

pub use stack::tag;
mod state;
pub(crate) use state::*;
pub use state::{PA_ABI_MAJOR, PA_ABI_MINOR, PA_ABI_VERSION, version_string, version_compatible, PA_CAPABILITY_HEADER_SIZE, PA_CAPABILITY_MAX_SIZE, capability_version_compatible, VersionMismatch, pa_host, PA_ABI_SIZE, HostView, view_host, boundary, boundary_ptr, pa_state, pa_create, pa_setpath};
mod module_types;
pub use module_types::{pa_add_host_module, pa_module_setconst, pa_module_addfunction, pa_pushmodule, pa_module_addsubmodule, pa_type_expr_runtime_tag, pa_type_expr_named, pa_type_expr_list_of, pa_type_expr_dict_of, pa_type_expr_optional, pa_type_expr_union, pa_type_expr_callable, pa_type_expr_var, pa_type_expr_apply, pa_func_set_signature};
mod object_ops;
pub(crate) use object_ops::*;
pub use object_ops::{pa_set_object_ops, pa_set_type_ops, pa_raise_host_exception, pa_destroy, pa_interrupt, pa_clear_interrupt, pa_options};
mod execution;
pub use execution::{pa_exec_string, pa_exec_file, pa_set_program_filename, pa_set_memory_limit, pa_memory_used, pa_exec_bytecode, pa_errmsg, pa_version, pa_abi_version, pa_abi_size, pa_gettop, pa_settop, pa_pushvalue, pa_pop, pa_type, pa_typeid, pa_isnil, pa_isboolean, pa_isinteger, pa_isnumber, pa_isstring, pa_istable, pa_isfunction, pa_pushnil, pa_pushboolean, pa_pushinteger};
mod values;
pub(crate) use values::*;
pub use values::{pa_pushnumber, pa_pushstring, pa_pushbytes, pa_pushintstring, pa_pushhandle, pa_toboolean, pa_tointeger, pa_tonumber, pa_tostring, pa_tointstring, pa_tobytes, pa_writetobytes, pa_newtable, pa_newlist, pa_tohandle, pa_retain, pa_release, pa_getglobal, pa_setglobal, pa_call, pa_pcall, pa_resume, pa_throw};
mod registration;
pub(crate) use registration::*;
pub use registration::{pa_error, pa_register, pa_newtype};
mod handles;
pub(crate) use handles::*;
pub use handles::{pa_newhandle, pa_getfield, pa_setfield, pa_gettable, pa_settable, pa_rawget, pa_rawset, CapabilitySlot, pa_setcapability_async, pa_setcapability};

