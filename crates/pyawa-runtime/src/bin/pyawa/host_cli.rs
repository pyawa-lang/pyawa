// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use core::ffi::{c_char, c_void};
use pyawa_abi::capability::{PA_ASYNC_OK, PA_DOMAIN_CLOCK, PA_DOMAIN_FS, PA_DOMAIN_NET};
use pyawa_abi::{
    pa_setcapability, pa_setcapability_async,
    pa_create, pa_destroy, pa_errmsg, pa_exec_bytecode, pa_exec_string, pa_host,
    pa_set_memory_limit, pa_set_program_filename,
    pa_state, status, PA_ABI_SIZE, PA_ABI_VERSION,
};
use pyawa_capabilities::fs::CapStatus;
use pyawa_runtime::{PlatformClock, PlatformFs, PlatformNet};
use std::ffi::CString;
use pyawa_core::compile::{check_source, CheckTier, Diagnostic, Mode};
use pyawa_runtime::pyac;

#[path = "host_cli/part01.rs"]
mod part01;
pub(crate) use part01::*;
pub use part01::{run};
#[path = "host_cli/part02.rs"]
mod part02;
pub(crate) use part02::*;
