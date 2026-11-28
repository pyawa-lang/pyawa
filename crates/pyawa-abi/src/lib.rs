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

pub use stack::tag;
use stack::{tag_of, truthy, VirtualStack};

// ---- 状态码（`AB-19`／`AB-20`）----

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

/// ABI 主版本（`AB-41`：改既有槽位语义／删函数／改结构体字段形状 ⇒ 主版本 +1，旧宿主 `create` 必须失败）。
pub const PA_ABI_MAJOR: u32 = 1;
/// ABI 次版本（`AB-41`：**末尾追加**函数 ⇒ 次版本 +1，旧宿主仍可用）。
///
/// **1**（`P3-29`，2026-10-18）：`net` 域 vtable 加 `socketpair` 槽（`CP-38`）——那是对**能力接口**
/// 的追加式改动，按 `AB-39` 三份契约共用一个版本号 ⇒ 本号随 `CP-30` 升次版本。
///
/// **2**（round 15，2026-10-24）：`fs` 域 vtable **表尾追加** `stat_times` 槽（`CP-30`；读文件
/// 时间戳，供 `os.stat_result` 的 `st_mtime` 一族）。属 `AB-41` 的"末尾追加"⇒ 旧宿主（1.1）的
/// vtable 只是少了这一格，本运行时按 `CP-3` 把它当"该操作未实现"，不受影响。
///
/// **3**（round 16，2026-10-24）：`clock` 域 vtable **表尾追加** `localtime`／`strftime`／`mktime`
/// 三槽（`CP-30`；供 `time.strftime`／`asctime`／`ctime`／`mktime` 与真实时区）。同属"末尾追加"
/// ⇒ 旧宿主（1.2）少了这三格，消费方按 `CP-3` 当未实现（`time` 侧有纯 UTC 回退）。
pub const PA_ABI_MINOR: u32 = 18;
/// `AB-45` 的宏 `PA_ABI_VERSION` 的取值：**主版本在高 16 位**（编码由本实现定，写进头文件）。
pub const PA_ABI_VERSION: u32 = (PA_ABI_MAJOR << 16) | PA_ABI_MINOR;

/// `AB-39`：嵌入 API ＋ 能力接口 ＋ 宿主对象契约**共用**这一个版本号（它也是 `CP-30` 的版本字段）。
pub fn version_string(version: u32) -> String {
    format!("{}.{}", version >> 16, version & 0xFFFF)
}

/// 版本兼容判定（`AB-41` 的"允许的改动"矩阵）：**主版本相同**即可用；
/// 次版本差异只意味着函数表在表尾多了几项（`AB-44`）。
pub fn version_compatible(host_version: u32) -> bool {
    (host_version >> 16) == PA_ABI_MAJOR
}

// ---- `CP-30`：域 vtable 的公共头与注册时校验 ----

/// `CP-30`：**所有域 vtable 的公共头**字节数 —— `version: u32` ＋ `size: u32`（`repr(C)` 前两字段）。
///
/// 注册入口只按这个**公共头**读（本 ABI 不解释各域形状，`AB-32`）；逐域槽位形状归
/// `docs/SPEC-capabilities.md`（`CP-`）与 `pyawa-capabilities` crate。
pub const PA_CAPABILITY_HEADER_SIZE: u32 = 8;

/// `CP-30`：vtable `size` 字段的**合理性上限**（拒绝"荒唐尺寸"这种明显撒谎／写坏的宿主）。
///
/// 这是注册入口能做的**通用**上界：本 crate 不依赖各域形状（`AB-32`／反了会成环）⇒ 逐域
/// **最小**尺寸由**消费方**按 `AB-43` 的 `min(宿主 size, 自身 size)` 再兜一层（如实留在报告里）。
pub const PA_CAPABILITY_MAX_SIZE: u32 = 4096;

/// `AB-41` 在**能力接口注册**这一面的兼容判定：**主版本相同**，且宿主的次版本**不高于**运行时。
///
/// - 宿主次版本**较低** ⇒ 它的函数表在表尾少了几个较新的追加槽位 ⇒ 运行时**仍可用**（旧宿主可用）；
/// - 宿主次版本**较高** ⇒ 它期望运行时提供较新的追加槽位，而运行时没有 ⇒ **必须失败**
///   （`AB-41` 只承诺"旧宿主仍可用"，不承诺"新宿主对旧运行时可用"）。
pub fn capability_version_compatible(host_version: u32) -> bool {
    let host_major = host_version >> 16;
    let host_minor = host_version & 0xFFFF;
    host_major == PA_ABI_MAJOR && host_minor <= PA_ABI_MINOR
}

/// 读一个域 vtable 的**公共头** `(version, size)`（`CP-30`）。
///
/// # Safety
///
/// 调用方（`pa_setcapability` 的宿主契约）**必须**保证 `implementation` 指向一个在本次调用期间
/// 有效、且至少可读 [`PA_CAPABILITY_HEADER_SIZE`] 字节的对象——这是 `CP-30` 对宿主的义务。
/// 用 `read_unaligned`：宿主可能把 vtable 放在任意对齐的存储里（`AB-43` 只约束字节布局）。
unsafe fn capability_header(implementation: *const c_void) -> (u32, u32) {
    // SAFETY: 由调用方按本函数 Safety 段保证可读 8 字节。
    let version = unsafe { (implementation.cast::<u32>()).read_unaligned() };
    // SAFETY: 同上（偏移 4 字节仍在公共头内）。
    let size = unsafe { (implementation.cast::<u32>()).add(1).read_unaligned() };
    (version, size)
}

/// `CP-30`＋`AB-41`：校验一个 vtable 公共头；合法返 `Ok`，不合法返**可诊断的原因**。
fn validate_capability_header(host_version: u32, host_size: u32) -> Result<(), String> {
    if host_size < PA_CAPABILITY_HEADER_SIZE {
        return Err(format!(
            "vtable 头尺寸不合法：宿主声明 size={host_size}，最小 {PA_CAPABILITY_HEADER_SIZE} 字节（CP-30）"
        ));
    }
    if host_size > PA_CAPABILITY_MAX_SIZE {
        return Err(format!(
            "vtable 头尺寸不合法：宿主声明 size={host_size}，超过合理上限 {PA_CAPABILITY_MAX_SIZE}（CP-30）"
        ));
    }
    if !capability_version_compatible(host_version) {
        let host_major = host_version >> 16;
        let host_minor = host_version & 0xFFFF;
        if host_major != PA_ABI_MAJOR {
            return Err(format!(
                "ABI 版本不兼容：宿主能力接口 {}（主 {host_major}）、运行时 {}（主 {}）；主版本不符必须失败（AB-41）",
                version_string(host_version),
                version_string(PA_ABI_VERSION),
                PA_ABI_MAJOR
            ));
        }
        return Err(format!(
            "ABI 版本不兼容：宿主能力接口次版本 {host_minor} 高于运行时 {PA_ABI_MINOR}（AB-41：运行时没有较新的追加槽位）"
        ));
    }
    Ok(())
}

/// 版本不兼容时的**可诊断**信息（`AB-40`：**禁止**静默降级）。
///
/// 这里只负责"造出这份信息"；它**经由哪条路**交回宿主（`pa_errmsg` 还是别处）
/// 属于上面那条待裁口径。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VersionMismatch {
    /// 宿主编译时的版本号。
    pub host_version: u32,
    /// 本运行时自己的版本号。
    pub runtime_version: u32,
}

impl VersionMismatch {
    /// 人类可读的诊断串（含两侧版本，`T-AB-4`）。
    pub fn message(&self) -> String {
        format!(
            "ABI 版本不兼容：宿主 {}（主 {}）、运行时 {}（主 {}）",
            version_string(self.host_version),
            self.host_version >> 16,
            version_string(self.runtime_version),
            self.runtime_version >> 16
        )
    }
}

// ---- 宿主结构（`AB-8`／`AB-43`）----

/// 宿主在 `create` 时传来的结构（`AB-8`：含**能力接口实现**；`AB-43`：含 `(abi_size, abi_version)`）。
///
/// `abi_size` 放在**偏移 0**：`AB-43` 要求运行时以 `min(宿主 size, 自身 size)` 为界读取、
/// **禁止**越界读——所以"宿主声明的尺寸"必须能在读到任何其它字段之前先读到。
///
/// 能力接口 vtable 的**形状**归属 `docs/SPEC-capabilities.md`（`CP-`）；本层只存一个不透明指针
/// （`AB-32`：本 ABI 只提供注册入口）。
#[repr(C)]
pub struct pa_host {
    /// 宿主编译时**本结构体**的字节数（`AB-43` 的 `abi_size`）。
    pub abi_size: usize,
    /// `AB-39` 的共用版本号。
    pub abi_version: u32,
    /// 能力接口实现（形状引 `CP-`）；`NULL` ＝ 一个域都没提供（`CP-5` 的"未提供"）。
    pub capabilities: *const c_void,
}

/// `AB-45` 的宏 `PA_ABI_SIZE` 的取值：本结构体的字节数。
pub const PA_ABI_SIZE: usize = size_of::<pa_host>();

/// **有界读取**（`AB-43`）：从宿主编译时的结构里只读 `min(宿主声明尺寸, 自身尺寸)` 范围内的东西。
///
/// 读不到的字段是 `None`——**不是**默认值（`AB-40`：禁止静默降级）。
#[derive(Clone, Copy, Debug)]
pub struct HostView {
    /// 宿主声明的尺寸（读到 `abi_size` 字段本身才能拿到；太小则是 `None`）。
    pub abi_size: Option<usize>,
    /// 宿主的版本号（尺寸不够覆盖它则是 `None`）。
    pub abi_version: Option<u32>,
    /// 能力接口指针（尺寸不够覆盖它则是 `None`）。
    pub capabilities: Option<*const c_void>,
}

/// 读宿主结构（`AB-43`）。`host` 为 `NULL` 时全是 `None`。
///
/// # Safety
///
/// `host` 要么是 `NULL`，要么指向一块至少 `size_of::<usize>()` 字节可读的内存
/// （宿主编译时的 `pa_host`）。
pub unsafe fn view_host(host: *const pa_host) -> HostView {
    if host.is_null() {
        return HostView {
            abi_size: None,
            abi_version: None,
            capabilities: None,
        };
    }
    // SAFETY: 由调用方保证至少能读一个 usize（见 Safety 段）。
    let declared = unsafe { core::ptr::read_unaligned(core::ptr::addr_of!((*host).abi_size)) };
    let limit = declared.min(PA_ABI_SIZE);
    let version_offset = core::mem::offset_of!(pa_host, abi_version);
    let capabilities_offset = core::mem::offset_of!(pa_host, capabilities);
    let abi_version = if limit >= version_offset + size_of::<u32>() {
        // SAFETY: 偏移落在宿主声明的尺寸内。
        Some(unsafe { core::ptr::read_unaligned(core::ptr::addr_of!((*host).abi_version)) })
    } else {
        None
    };
    let capabilities = if limit >= capabilities_offset + size_of::<*const c_void>() {
        // SAFETY: 同上。
        Some(unsafe { core::ptr::read_unaligned(core::ptr::addr_of!((*host).capabilities)) })
    } else {
        None
    };
    HostView {
        abi_size: Some(declared),
        abi_version,
        capabilities,
    }
}

// ---- panic 边界（`AB-3`／`CX-11`／`DESIGN.md` §3 不变量 3）----

/// **被捕获的 panic 文本**（第 327 轮）：`boundary` 只把 panic 折成 `PA_ERR_RUNTIME` ✗，
/// `pa_errmsg` 那时是**空的** ✗ ⇒ 宿主只看到"状态 1、没有消息" ✓，完全没有抓手 ✓
/// （上限诊断里那一族 `<无 errmsg>：状态 1` × **29** 个模块就是这么来的 ✓）。
/// 这里用一个**进程级槽**接住 panic 的渲染文本，再由 `pa_exec_string` 回填进该次调用的
/// `state.message` ✓（**按次清除、按次回填** ✓ —— 不跨调用泄漏 ✓）。
static PANIC_TEXT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static PANIC_HOOK: std::sync::Once = std::sync::Once::new();

/// 装一次 panic 钩子：把渲染文本抄进 [`PANIC_TEXT`]，**并且照旧调用原钩子**（stderr 上仍然看得到 ✓）。
fn install_panic_hook() {
    PANIC_HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if let Ok(mut slot) = PANIC_TEXT.lock() {
                // **带上位置**（第 329 轮）：只有一句 `RefCell already mutably borrowed` 是不够的 ✓
                // ⇒ 把 `file:line:col` 一起记下 ✓，回落时就能直接指到那处借用的代码 ✓。
                let where_ = info
                    .location()
                    .map(|location| format!("{}:{}:{}", location.file(), location.line(), location.column()))
                    .unwrap_or_else(|| "<无位置>".to_owned());
                *slot = Some(format!("{where_}：{}", info));
            }
            previous(info);
        }));
    });
}

/// 取走当前线程刚记下的 panic 文本（**取走即清** ✓）。
fn take_panic_text() -> Option<String> {
    PANIC_TEXT.lock().ok().and_then(|mut slot| slot.take())
}

/// 每个导出入口都要走的边界：**panic 绝不允许跨 FFI 边界**。
///
/// 被捕获时返回 `PA_ERR_RUNTIME`（`T-AB-2` 只要求"被捕获、返回状态码、进程不崩"）。
/// 更精确的映射（脚本异常 vs 内部缺陷）等错误信息归属定下来后再细分。
pub fn boundary<F>(body: F) -> i32
where
    F: FnOnce() -> i32,
{
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(status::PA_ERR_RUNTIME)
}

/// **宿主 C 函数的同一性比较**（`AB-69` 的签名按函数指针查）。
///
/// 口径：宿主在同一个进程里把**注册时用的那个指针**再传给 `pa_func_set_signature` ⇒ 值相等
/// 就够用；Rust 的"跨 codegen unit 地址可能不同"警告在本用法下不成立（双方都是宿主传进来的
/// 同一个函数指针值），故在此集中 `allow` 并注释，不散落到调用点。
#[allow(unpredictable_function_pointer_comparisons)]
fn same_host_function(left: host::PaHostFn, right: host::PaHostFn) -> bool {
    left == right
}

/// **`AB-52`／M4**：把注册时 `pa_sig` 里的 `type_expr` 字符串求值成 `TyExpr`
/// （与 `AB-69` 的句柄**同一表示**，`TS-56`）。
///
/// 失败策略（`TS-54`，未发布窗口内严格）：
/// - 语法错／未知名／形态不合法 ⇒ `Err(可诊断消息)`，调用方回 `PA_ERR_INVALID`（**不静默降级**）；
/// - **前向引用**暂未解析到（`ResolveError::Deferred`）⇒ 该形参/返回落 [`host_signature::TyExpr::Platform`]
///   （平台类型：不检查；显式前向引用允许延迟，见 `TS-52`）；
/// - `type_expr == NULL` ⇒ 未声明类型 ⇒ 同样 `Platform`。
///
/// 返回 `(params, ret, has_declared)`；`has_declared=false` ⇒ 整条签名没有任何类型信息
/// （不必进 `host_typed_signatures`，保持"未声明 ⇒ 与今天完全一致"）。
fn evaluate_pa_sig_types(
    state: &pa_state,
    signature: &host::Signature,
    scope_globals: Option<NonNull<Header>>,
) -> Result<(Vec<host_signature::TyExpr>, Option<host_signature::TyExpr>, bool), String> {
    use pyawa_core::type_expr::{
        evaluate_type_expression, ResolveError, ResolveScope, TypeAnnotationError,
    };
    let scope = ResolveScope {
        instance: &state.instance,
        globals: scope_globals,
        tparams: &[],
    };
    let mut has_declared = false;
    let mut evaluate = |text: &str| -> Result<host_signature::TyExpr, String> {
        has_declared = true;
        match evaluate_type_expression(&scope, text) {
            Ok(semantic) => Ok(host_signature::TyExpr::from(semantic)),
            // 前向引用延迟：落平台类型（显式延迟，不是"把坏注解吞掉"）。
            Err(TypeAnnotationError::Resolve(ResolveError::Deferred(_))) => {
                Ok(host_signature::TyExpr::Platform)
            }
            Err(TypeAnnotationError::Syntax(error)) => Err(format!(
                "`AB-52`：`type_expr` 语法错（{error:?}）"
            )),
            Err(TypeAnnotationError::Resolve(error)) => {
                Err(format!("`AB-52`：`type_expr` 求值失败（{error}）"))
            }
        }
    };
    let mut params = Vec::with_capacity(signature.params.len());
    for param in &signature.params {
        match &param.type_expr {
            Some(text) => params.push(evaluate(text)?),
            None => params.push(host_signature::TyExpr::Platform),
        }
    }
    let ret = match &signature.ret_expr {
        Some(text) => Some(evaluate(text)?),
        None => None,
    };
    Ok((params, ret, has_declared))
}

/// 把 `AB-52` 字符串求值出的签名登记进 `host_typed_signatures`（`AB-69` 的同一账本）：
/// - 边界运行期检查与编译期调用点检查由此对字符串通道**同样生效**（`TS-56`）；
/// - 同一 C 函数已有 `AB-69` 句柄签名 ⇒ **不覆盖**（句柄更精确；两者应同表示，冲突以句柄为准）。
fn register_pa_sig_typed_signature(
    state: &mut pa_state,
    function: host::PaHostFn,
    params: Vec<host_signature::TyExpr>,
    ret: Option<host_signature::TyExpr>,
    flags: u32,
) {
    if state
        .host_typed_signatures
        .iter()
        .any(|signature| same_host_function(signature.function, function))
    {
        return;
    }
    state
        .host_typed_signatures
        .push(host_signature::TypedSignature {
            function,
            params,
            ret,
            tparams: Vec::new(),
            flags,
        });
}

/// **`AB-69`**：把本实例已声明的 `pa_type_expr` 签名投影成编译期声明表（`TS-47` 调用点检查用）。
///
/// 同一 C 函数注册多次 ⇒ 每个注册名都带同一份声明 ✓（同实现同签名）。
fn compiled_host_signatures(state: &pa_state) -> Vec<HostFunctionSignature> {
    let mut signatures = Vec::new();
    for signature in &state.host_typed_signatures {
        let parameters: Vec<Option<String>> = signature
            .params
            .iter()
            .map(host_signature::static_label)
            .collect();
        let returns = signature.ret.as_ref().and_then(host_signature::static_label);
        for header in &state.host_functions {
            // SAFETY: host_functions 只存本实例的宿主函数对象。
            let host = unsafe { &*header.as_ptr().cast::<host::HostFunction>() };
            if !same_host_function(host.function_pointer(), signature.function) {
                continue;
            }
            signatures.push(HostFunctionSignature {
                name: host.host_name().to_owned(),
                parameters: parameters.clone(),
                returns: returns.clone(),
            });
        }
    }
    signatures
}

/// **指针版边界**：`boundary` 只适配返回 `i32` 的入口（`AB-19`），返回借用视图
/// （`*const c_char`）的入口用它。
///
/// 被捕获时：返回 `NULL`（`AB-15`／`AB-48`：视图为空即"取不到"）**并且**把说明写进该实例的
/// `state.message`（`pa_errmsg` 取回，`AB-21`）——**不改既有栈契约**（`§15` 里这四行的栈契约
/// 都是 `—`）。`state` 为 `NULL` 时只返回 `NULL`（没有可写的实例消息）。
///
/// 与 [`boundary`] 一样，调用点必须自己把 body 包好：本函数只负责"panic 不外逃"。
///
/// # Safety
///
/// `state` 要么是 `NULL`，要么是 `pa_create` 交回且尚未销毁的指针（只在 panic 回填消息时用）。
pub unsafe fn boundary_ptr<F>(state: *mut pa_state, body: F) -> *const c_char
where
    F: FnOnce() -> *const c_char,
{
    install_panic_hook();
    let _ = take_panic_text();
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(pointer) => pointer,
        Err(_) => {
            let detail = take_panic_text().unwrap_or_else(|| "<无位置>".to_owned());
            // SAFETY: 调用方按 Safety 段保证 state 要么 NULL、要么是存活实例。
            if let Some(state) = unsafe { state.as_mut() } {
                let merged = match state.message_text() {
                    Some(existing) => format!("{existing}（ABI 边界捕获到 panic：{detail}）"),
                    None => format!("ABI 边界捕获到 panic，视图无效（`CX-11`）：{detail}"),
                };
                state.set_message(&merged);
            }
            core::ptr::null()
        }
    }
}

/// 取状态；诊断实例（`AB-56`）除 `pa_errmsg`／`pa_destroy` 外一律 `PA_ERR_ABI`。
///
/// 定义放在**使用点之前**：`macro_rules!` 是文本作用域，执行三件套（`§15.3` 靠前）
/// 也必须能用它。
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

// ---- 实例生命周期（`AB-55`／`AB-56`／`AB-57`）----

/// **`AB-73`**：一个宿主类型的回调记录（`pa_set_type_ops` 写入；类型对象只存不透明字）。
struct ObjectOpsRecord {
    /// 所属实例（回调拿到 `pa_state *` 用；实例存活期间有效）。
    state: *mut pa_state,
    /// 回调副本（按自带尺寸读；`AB-43`）。
    ops: host::TypeOps,
}

/// 实例句柄（`AB-14`：宿主只见**不透明**指针；头部与类型对象**禁止**出现在签名里）。
///
/// 名字照 C 侧（`AB-45` 的单一头文件里就写作 `pa_state`），故这里显式关掉命名检查。
///
/// 字段是本 crate 私有的；宿主拿到的只是 `*mut pa_state`。
#[allow(non_camel_case_types)]
pub struct pa_state {
    /// 被驱动的实例（`OM-15`：类型注册表与对象堆都按实例存放）。
    instance: Instance,
    /// **`AB-9`／`AB-13`**：每实例的虚拟栈。
    stack: VirtualStack,
    /// 上一次 `pa_tostring` 之类"借用视图"的落点（宿主禁止在后续调用之后继续使用，`AB-48`）。
    view: Option<Vec<u8>>,
    /// **模块全局**（`pa_getglobal`／`pa_setglobal` 的落点；`pa_register` 也往这里放）。
    globals: NonNull<Header>,
    /// 宿主函数对象的类型（每实例注册一次；`OM-15`：类型注册表按实例存放）。
    host_function_type: Option<NonNull<pyawa_core::TypeObject>>,
    /// 本实例注册过的宿主函数对象（**持有一份引用**，便于签名查询与析构时归还）。
    host_functions: Vec<NonNull<Header>>,
    /// **`AB-73`**：绑定方法对象（`HostBoundMethod`）的类型（每实例一次，惰性创建）。
    host_bound_method_type: Option<NonNull<pyawa_core::TypeObject>>,
    /// **`AB-74`**：宿主经 `pa_raise_host_exception` 记录的类型化异常（边界处重抛；新引用）。
    host_exception: Option<NonNull<Header>>,
    /// 本实例注册过的宿主类型（`AB-35`；`kind` → 类型）。
    host_types: Vec<host::RegisteredType>,
    /// **`AB-32`／`AB-33`**：十个能力域的注册状态（域索引见 [`capability`]）。
    capabilities: [CapabilitySlot; capability::DOMAIN_COUNT],
    /// `paL_ref` 的注册表（每实例一份；**持有**引用，`AB-15`）。
    registry: Vec<Option<NonNull<Header>>>,
    /// **`AB-53`／`AB-54`**：注册账本——`.pyi` 导出与运行期读的是**同一份数据**。
    registrations: Vec<export::Registration>,
    /// **`AB-56`**：诊断实例——ABI 不匹配时交出的那个，只有 `pa_errmsg`／`pa_destroy` 可用。
    diagnostic: bool,
    /// **`AB-48`**：错误信息**归属实例**，保留到下一次可能改写它的调用；`pa_errmsg` 返回借用。
    message: Option<CString>,
    /// **`co_filename` 的来源**（round 176）：CLI 在 `pa_exec_bytecode`／`pa_exec_string` 前设置；
    /// 未设置时用测试占位名 `<pyawa-test>` ✓（`test_frame.ReprTest.test_repr` 要真实路径 ✓）。
    program_filename: Option<String>,
    /// **`AB-67`**：本实例注入过的宿主模块（宿主持有不透明句柄；模块对象由 `sys.modules`
    /// 与这里**各持一份引用**，故脚本从 `sys.modules` 删掉也不会让句柄悬空 ✓）。
    host_modules: Vec<Box<HostModule>>,
    /// **`AB-67`** 的生命周期守卫：宿主函数回调期间（VM 正在执行）**禁止改模块结构** ✗。
    /// 只在模块注册 API 里检查；置位／复位在 [`host_function_call`] 的边界内。
    in_host_callback: bool,
    /// **`AB-69`**：本实例创建的 `pa_type_expr` 句柄（宿主只能当不透明指针传回；`pa_destroy` 后失效）。
    host_tys: Vec<Box<host_signature::TyExpr>>,
    /// **`AB-69`**：已声明的宿主函数签名（按宿主 C 函数指针查；每个函数至多一条）。
    host_typed_signatures: Vec<host_signature::TypedSignature>,
    /// **`AB-73`**：宿主类型的 `pa_type_ops` 记录（类型对象的不透明字指向 `Box` 内容；
    /// `pa_destroy` 时随实例释放）。
    object_ops: Vec<Box<ObjectOpsRecord>>,
    /// **`AB-69`**："签名与函数同一时刻给"的判据：每次注册记下当时的执行序号；
    /// 声明签名时序号必须**未变**（说明注册后还没跑过任何脚本）✓。
    host_function_serials: Vec<(host::PaHostFn, u64)>,
    /// 本实例已经开始的执行序号（每次 `pa_exec_*` 进来自增）。
    exec_serial: u64,
}

/// **`AB-67`**：一个已注入宿主模块的 ABI 侧记录（宿主拿到的 `pa_module` 就是指向它的不透明指针）。
struct HostModule {
    /// 模块对象（`AttributeObject`，名字空间挂在实例字典上）。**它同时是存活锚点**：
    /// `new_host_module` 交回的初始引用一直留在这里（实例销毁时随堆释放）⇒ 就算脚本把
    /// `sys.modules` 里的条目删了，名字空间也不会先被回收 ✓。
    object: NonNull<Header>,
    /// **完整点分名**（`sys.modules` 的键）。
    full_name: String,
}

impl pa_state {
    /// **Rust 级**的实例借用（组合根用：`pyawa-runtime` 要往实例里装 stdlib 模块 ✓）。
    ///
    /// 不是 C ABI 的一部分（`AB-` 面里没有它 ✓）——C 宿主一律走 `pa_*` 函数 ✓。
    pub fn instance(&self) -> &Instance {
        &self.instance
    }

    /// **脚本全局字典**（Rust 级访问器；不是 C ABI 面 `AB-` 的一部分）。
    ///
    /// 组合根在 `pa_exec_*` 之前要装 `__file__`：参照口径是**绝对路径原样字节**（PEP 383），
    /// 而 C 面 `pa_pushstring`／`pa_setglobal` 只收 UTF-8 字符串 ⇒ 含孤立代理的脚本路径
    /// 无法经 C 面表达 ✗ ⇒ 由 `pyawa-runtime` 用本访问器**直接装** WTF-8 `str` ✓。
    pub fn globals(&self) -> NonNull<Header> {
        self.globals
    }

    /// 造一个新实例（`AB-55`：创建经出参交回，不接触栈）。
    fn new() -> Self {
        let instance = Instance::new();
        let globals = instance
            .alloc(DictObject::new(
                instance.type_named("dict").expect("dict 在引导期已登记"),
                core::cell::RefCell::new(Vec::new()),
            ))
            .into_raw()
            .cast::<Header>();
        // **`AB-68` 的前置**：ABI 宿主即使不装标准库，`import` 也必须有每实例的模块表与
        // `sys.path`（`IM-*` 的语义就是读这两处 ✓）。`paL_openlibs` 由组合根产物提供（§12.13 #1）。
        // 这里只装**最小 sys 骨架**（`sys.path` 空表 ＋ `sys.modules`），不装 builtins／标准库 ✓。
        install_minimal_sys(&instance);
        Self {
            instance,
            stack: VirtualStack::new(),
            view: None,
            globals,
            host_function_type: None,
            host_functions: Vec::new(),
            host_types: Vec::new(),
            capabilities: [CapabilitySlot::default(); capability::DOMAIN_COUNT],
            registry: Vec::new(),
            registrations: Vec::new(),
            diagnostic: false,
            message: None,
            program_filename: None,
            host_modules: Vec::new(),
            in_host_callback: false,
            host_tys: Vec::new(),
            host_typed_signatures: Vec::new(),
            object_ops: Vec::new(),
            host_bound_method_type: None,
            host_exception: None,
            host_function_serials: Vec::new(),
            exec_serial: 0,
        }
    }

    /// 造一个**诊断实例**（`AB-56`）：`reason` 是给宿主看的可诊断信息（`T-AB-4`）。
    fn diagnostic(reason: String) -> Self {
        let instance = Instance::new();
        let globals = instance
            .alloc(DictObject::new(
                instance.type_named("dict").expect("dict 在引导期已登记"),
                core::cell::RefCell::new(Vec::new()),
            ))
            .into_raw()
            .cast::<Header>();
        Self {
            instance,
            stack: VirtualStack::new(),
            view: None,
            globals,
            host_function_type: None,
            host_functions: Vec::new(),
            host_types: Vec::new(),
            capabilities: [CapabilitySlot::default(); capability::DOMAIN_COUNT],
            registry: Vec::new(),
            registrations: Vec::new(),
            diagnostic: true,
            // CString 只在内含 NUL 时失败；诊断串是自己拼的，不会含 NUL
            message: CString::new(reason).ok(),
            program_filename: None,
            host_modules: Vec::new(),
            in_host_callback: false,
            host_tys: Vec::new(),
            host_typed_signatures: Vec::new(),
            object_ops: Vec::new(),
            host_bound_method_type: None,
            host_exception: None,
            host_function_serials: Vec::new(),
            exec_serial: 0,
        }
    }

    /// 写一条错误信息（`pa_errmsg` 取回）。
    pub(crate) fn set_message(&mut self, message: &str) {
        // CString 只在内含 NUL 时失败；把 NUL 换成空格，避免整条信息丢掉
        self.message = CString::new(message.replace('\0', " ")).ok();
    }

    /// 读当前错误信息（借用）。
    pub(crate) fn message_text(&self) -> Option<String> {
        self.message
            .as_ref()
            .map(|text| text.to_string_lossy().into_owned())
    }
}

/// `pa_create(const pa_host *host, pa_state **out)`：创建实例（`AB-55`）。
///
/// 返回状态码；实例经 `*out` 交回。**ABI 不匹配时**（`AB-40`／`AB-41`）返回 `PA_ERR_ABI`，
/// 同时交出一个**诊断实例**（`AB-56`：只有 `pa_errmsg`／`pa_destroy` 可用）。
///
/// # Safety
///
/// `out` 必须是可写的 `pa_state *` 槽；`host` 要么是 `NULL`，要么指向宿主编译时的 `pa_host`
/// （`AB-43`：本函数只按 `min(宿主声明尺寸, 自身尺寸)` 读取）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_create(host: *const pa_host, out: *mut *mut pa_state) -> i32 {
    boundary(|| {
        if out.is_null() {
            return status::PA_ERR_INVALID;
        }
        // SAFETY: 由调用方保证 out 可写。
        unsafe { *out = core::ptr::null_mut() };
        if host.is_null() {
            // 宿主没传配置：这是宿主用法错误（不是 ABI 不兼容）
            return status::PA_ERR_INVALID;
        }
        // SAFETY: 由调用方保证 host 指向宿主编译时的 pa_host。
        let view = unsafe { view_host(host) };
        let compatible = matches!(view.abi_version, Some(version) if version_compatible(version));
        if !compatible {
            let host_version = view.abi_version.map(version_string).unwrap_or_else(|| {
                // 宿主声明的尺寸连版本字段都盖不住（`AB-43`：禁止越界读，故只能如实说）
                format!("未知（宿主只声明了 {} 字节）", view.abi_size.unwrap_or(0))
            });
            let reason = format!(
                "ABI 版本不兼容：宿主 {host_version}、运行时 {}（主 {}）",
                version_string(PA_ABI_VERSION),
                PA_ABI_MAJOR
            );
            let state = Box::new(pa_state::diagnostic(reason));
            // SAFETY: 由调用方保证 out 可写。
            unsafe { *out = Box::into_raw(state) };
            return status::PA_ERR_ABI;
        }
        // 能力接口实现（`AB-8`）：本层只记住它，域的注册/查询在 §15 的其余函数里
        // **不要**按 `DOMAIN_COUNT` 去读 `pa_host.capabilities` ✗：那个指针的**长度**没有随
        // 宿主声明带过来（实测：CLI 只放了 1 个槽 ⇒ 越界读 ⇒ `SIGABRT` ✓ 第 90 轮的真事 ✗）。
        // 注册一律走**按域**的 `pa_setcapability*`（`AB-33`／`AB-34`：逐域、带分类、有校验 ✓）。
        let state = Box::new(pa_state::new());
        // **平台相关只读常量的唯一注入点**（task-20 ✓；`DESIGN.md` §9 第 20 条／`CM-20`）：
        // 所有 ABI 宿主（CLI／语料 harness／C 程序）都经 `pa_create` 拿实例 ⇒ 在创建处注入一次，
        // 组合根（`pyawa-runtime`）与 CLI **不再各自补**（先前 CLI 手补、harness 没补 ⇒ 判据① 仪器
        // 里有 ~50 格假红 ✓）。`set_platform_constants` 收的是**整表**（`errno` 一族），
        // 数字随平台、映射按名字匹配 ✓。
        state
            .instance
            .set_platform_constants(platform_errno::HOST_ERRNO);
        // SAFETY: 同上。
        unsafe { *out = Box::into_raw(state) };
        status::PA_OK
    })
}

/// **最小 `sys` 骨架**（`AB-68` 的前置）：只装 `sys.path`（空表）与 `sys.modules`（含 `sys` 自己）。
///
/// 参照语义里 `sys` 也是模块对象（`import sys` 要能拿到它）；这里用与标准库组合根同一条形状：
/// 模块表（`Instance::modules`）与 `sys.modules` 是**同一份 dict**（一处真相 ✓），`sys` 本身是
/// `AttributeObject` 包着的名字空间 dict（`mounted_instance_dict` 可查 ✓）。
fn install_minimal_sys(instance: &Instance) {
    let modules = instance.new_dict();
    let sys_namespace = instance.new_dict();
    let path = instance.new_list(Vec::new());
    instance.dict_set(sys_namespace, "path", path);
    instance.dict_set(sys_namespace, "modules", modules);
    let name = instance.new_str("sys");
    instance.dict_set(sys_namespace, "__name__", name);
    let module_type = instance
        .type_named("module")
        .unwrap_or_else(|| instance.new_attribute_type("module"));
    let sys_object = instance
        .alloc(AttributeObject::new(
            module_type,
            core::cell::RefCell::new(Some(sys_namespace)),
        ))
        .into_raw()
        .cast::<Header>();
    instance.dict_set(modules, "sys", sys_object);
    instance.set_modules(Some(modules));
}

/// **把宿主给的目录表换成实例的 `sys.path`**（`AB-68`）：语义完全走 `IM-*`（只换 `sys.path`，
/// 路径访问仍由 `fs` 能力域夹根 ✓）。`entries` 已由调用方**拷贝**（宿主的缓冲区返回后可释放 ✓）。
fn set_search_path(instance: &Instance, entries: &[String]) -> bool {
    let Some(modules) = instance.modules() else {
        return false;
    };
    let Some(sys_module) = instance.dict_get(modules, "sys") else {
        return false;
    };
    let Some(namespace) = pyawa_core::mounted_instance_dict(instance, sys_module) else {
        return false;
    };
    let items: Vec<NonNull<Header>> = entries
        .iter()
        .map(|entry| instance.new_str(&guest_path_entry(entry)))
        .collect();
    let path = instance.new_list(items);
    instance.dict_set(namespace, "path", path);
    true
}

/// **宿主路径 ⇒ guest 名**（`AB-68`，`W6`）：`sys.path` 存的是 guest 名（VM 的 `resolve_path`
/// 按 guest 空间解释，再由 `fs` provider 映射回宿主）。Linux 上宿主绝对路径本来就以 `/` 开头、
/// 与 guest 同形 ⇒ **逐字节不变**；Windows 上 `D:\a\b` ⇒ `/D:/a/b`（盘符路径），相对路径**原样**
/// （VM 用 guest cwd 解析，而 guest cwd 初值取自宿主 cwd ⇒ 语义一致）。
fn guest_path_entry(entry: &str) -> String {
    if !cfg!(windows) {
        return entry.to_owned();
    }
    let unified = entry.replace('\\', "/");
    if unified.starts_with('/') {
        return unified; // 已是 guest 形（含 UNC）
    }
    let bytes = unified.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return format!("/{unified}");
    }
    entry.to_owned()
}

/// `pa_setpath(pa_state *state, const char *const *dirs, size_t n)`：**每实例 `sys.path`**（`AB-68`）。
///
/// `dirs == NULL` 或 `n == 0` ⇒ **清空**；否则逐项拷贝成 `str`（宿主缓冲区返回后可释放 ✓）。
/// 路径能不能读由 **`fs` 能力域**决定（`CP-21`／`AB-32`），本函数只决定"在哪找" ✓。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针；`dirs` 非 `NULL` 时必须指向 `n` 个
/// **NUL 结尾的 UTF-8 C 串**指针（每个非 `NULL`）。违反即返回 `PA_ERR_INVALID`，不解引用野指针。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_setpath(
    state: *mut pa_state,
    dirs: *const *const c_char,
    count: usize,
) -> i32 {
    boundary(|| {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return status::PA_ERR_INVALID;
        };
        if state.diagnostic {
            return status::PA_ERR_ABI;
        }
        let mut entries: Vec<String> = Vec::new();
        if count > 0 {
            if dirs.is_null() {
                return status::PA_ERR_INVALID;
            }
            entries.reserve(count);
            for index in 0..count {
                // SAFETY: 调用方保证 `dirs` 指向 `count` 个可读指针（本函数 Safety 段）。
                let pointer = unsafe { *dirs.add(index) };
                // SAFETY: 同上，每个指针是 NUL 结尾的 C 串。
                let Some(text) = (unsafe { host::read_c_string(pointer, 1 << 16) }) else {
                    return status::PA_ERR_INVALID;
                };
                entries.push(text);
            }
        }
        if set_search_path(&state.instance, &entries) {
            status::PA_OK
        } else {
            state.set_message("`sys` 模块未装配（`AB-68` 的前置失败）");
            status::PA_ERR_RUNTIME
        }
    })
}

// ---- `AB-67`：宿主模块注入（`pa_add_host_module` ＋ 原子 API）------------------------------

/// **`AB-67`** 的保留名（顶层模块）：这些名字归 Pyawa 自己（结构／标准库），宿主**不得**覆盖 ✓。
/// 追加式维护：以后标准库模块名稳定后，这里同步扩充；另外**注入时 `sys.modules` 里已有的名字**
/// 一律视为保留（见 [`reserved_module_name`]）✓。
const RESERVED_HOST_MODULE_NAMES: &[&str] = &["sys", "builtins", "_io", "io", "importlib", "_imp"];

/// 简单标识符（模块名）：首字符字母或 `_`，其余字母／数字／`_`；`AB-67` 的树形名字**不允许点** ✗
/// （带点名的子树走 `pa_module_addsubmodule`）。
fn simple_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    if !(first.is_alphabetic() || first == '_') {
        return false;
    }
    characters.all(|character| character.is_alphanumeric() || character == '_')
}

/// 顶层模块名是否保留（静态名单 ＋ 本实例 `sys.modules` 已有名字）。
fn reserved_module_name(instance: &Instance, modules: NonNull<Header>, name: &str) -> bool {
    RESERVED_HOST_MODULE_NAMES.contains(&name) || instance.dict_get(modules, name).is_some()
}

/// 建一个**普通 Python 模块对象**：名字空间 dict ＋ `__name__` ＋ `AttributeObject`（`module` 类型）。
///
/// 返回 `(模块对象, 名字空间)`；模块对象的**初始引用**由调用方持有（随后交给 `sys.modules`／父模块／
/// 本实例的宿主模块表，具体见各 API）。
fn new_host_module(instance: &Instance, full_name: &str) -> (NonNull<Header>, NonNull<Header>) {
    let namespace = instance.new_dict();
    let name = instance.new_str(full_name);
    instance.dict_set(namespace, "__name__", name);
    let module_type = instance
        .type_named("module")
        .unwrap_or_else(|| instance.new_attribute_type("module"));
    let object = instance
        .alloc(AttributeObject::new(
            module_type,
            core::cell::RefCell::new(Some(namespace)),
        ))
        .into_raw()
        .cast::<Header>();
    (object, namespace)
}

/// 把模块句柄解析成记录（**只认本实例登记过的指针** ✓：不 deref 任意宿主指针，避免 UB）。
fn host_module_record<'a>(state: &'a pa_state, handle: *mut c_void) -> Option<&'a HostModule> {
    if handle.is_null() {
        return None;
    }
    state
        .host_modules
        .iter()
        .find(|module| core::ptr::addr_of!(***module) as *const HostModule as *mut c_void == handle)
        .map(|module| module.as_ref())
}

/// 取模块的名字空间（`mounted_instance_dict` 的同一份 dict；对象由记录持引用 ⇒ 存活 ✓）。
fn module_namespace(instance: &Instance, module: &HostModule) -> Option<NonNull<Header>> {
    pyawa_core::mounted_instance_dict(instance, module.object)
}

/// 模块注册类 API 的**统一前置检查**：诊断实例／回调期间／坏句柄 ⇒ 状态码。
fn module_edit_gate(state: &mut pa_state, handle: *mut c_void) -> Result<(), i32> {
    if state.diagnostic {
        return Err(status::PA_ERR_ABI);
    }
    if state.in_host_callback {
        state.set_message("`AB-67`：宿主函数回调内部禁止改模块结构（setup 阶段或两次调用之间才行）");
        return Err(status::PA_ERR_INVALID);
    }
    if host_module_record(state, handle).is_none() {
        state.set_message("`AB-67`：模块句柄无效（只认本实例 `pa_add_host_module`／`pa_module_addsubmodule` 交回的）");
        return Err(status::PA_ERR_INVALID);
    }
    Ok(())
}

/// **`AB-67`**：`pa_add_host_module(st, name, pa_module *out)` —— 建一个**顶层宿主模块**并登记进
/// 本实例的 `sys.modules`（`import <name>` 从第一行就能拿到 ✓）。名字不得是保留名／重复名，
/// 且必须是**简单标识符**（树形子模块走 `pa_module_addsubmodule`）。
///
/// # Safety
///
/// `state` 存活；`name` 是 NUL 结尾 UTF-8；`out` 可写（成功时写入不透明句柄，失败不动）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_add_host_module(
    state: *mut pa_state,
    name: *const c_char,
    out: *mut *mut c_void,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if state.diagnostic {
            return status::PA_ERR_ABI;
        }
        if state.in_host_callback {
            state.set_message("`AB-67`：宿主函数回调内部禁止改模块结构");
            return status::PA_ERR_INVALID;
        }
        if out.is_null() {
            return status::PA_ERR_INVALID;
        }
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        if !simple_identifier(&text) {
            state.set_message("`AB-67`：模块名必须是简单标识符（点分名走子模块 API）");
            return status::PA_ERR_INVALID;
        }
        let Some(modules) = state.instance.modules() else {
            return status::PA_ERR_RUNTIME;
        };
        if reserved_module_name(&state.instance, modules, &text) {
            state.set_message(&format!(
                "`AB-67`：模块名 `{text}` 是保留名或已存在（禁止覆盖内置模块）"
            ));
            return status::PA_ERR_INVALID;
        }
        let (object, namespace) = new_host_module(&state.instance, &text);
        // `sys.modules[<name>] = 模块对象`（`dict_set` 自己加一份引用 ✓）。
        state.instance.dict_set(modules, &text, object);
        // `namespace` 由模块对象持有（`mounted_instance_dict` 现取）⇒ 这里只锚住对象 ✓。
        let _ = namespace;
        state.host_modules.push(Box::new(HostModule {
            object,
            full_name: text,
        }));
        let handle = state
            .host_modules
            .last_mut()
            .expect("刚 push 过")
            .as_mut() as *mut HostModule as *mut c_void;
        // SAFETY: out 可写（上面检查过）。
        unsafe { *out = handle };
        status::PA_OK
    })
}

/// **`AB-78`**：模块注入函数的**统一投影**——"向模块对象写属性"（属性查找唯一，`AB-75`）。
///
/// 成功 ⇒ `PA_OK`；失败（模块对象拒写等）⇒ 归还异常引用并如实报错（`AB-22`）。
fn module_attribute_write(
    state: &mut pa_state,
    module_object: NonNull<Header>,
    name: &str,
    value: NonNull<Header>,
) -> i32 {
    match pyawa_core::attribute_write(&state.instance, module_object, name, value) {
        Ok(()) => status::PA_OK,
        Err(error) => {
            if let pyawa_core::ExecError::Raised { exception } = &error {
                // 宿主侧只取状态码＋消息：显式丢弃异常引用（RAII 幂等）。
                exception.discard();
            }
            state.set_message("`AB-78`：向模块对象写属性失败");
            status::PA_ERR_RUNTIME
        }
    }
}

/// **`AB-67`**：`pa_module_setconst(st, module, name)` —— 把**栈顶**的值装成模块常量（**消费**栈顶，
/// 语义同 `pa_setglobal`；值可以是裸数据或不透明句柄 ✓）。
///
/// # Safety
///
/// `state` 存活；`module` 是本实例交回的句柄；`name` 是 NUL 结尾 UTF-8。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_module_setconst(
    state: *mut pa_state,
    module: *mut c_void,
    name: *const c_char,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if let Err(code) = module_edit_gate(state, module) {
            return code;
        }
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        if !simple_identifier(&text) {
            return status::PA_ERR_INVALID;
        }
        let Some(slot) = state.stack.pop_slot() else {
            return status::PA_ERR_INVALID;
        };
        let module_object = host_module_record(state, module)
            .map(|module| module.object)
            .expect("gate 已确认句柄有效");
        let code = module_attribute_write(state, module_object, &text, slot.object);
        if slot.owned {
            // 栈交出一份引用；属性写自己又加了一份 ⇒ 把栈这份还掉 ✓（借用则不用动）。
            // SAFETY: slot.object 由本状态持有／借用，存活。
            unsafe { state.instance.release_object(slot.object.as_ptr()) };
        }
        code
    })
}

/// **`AB-67`**：`pa_module_addfunction(st, module, name, fn, const pa_sig *sig)` —— 把**宿主函数**
/// 装进模块（签名**必须同时给**，`AB-25`／`AB-51`；后续 `AB-69` 的 `pa_type_expr` 签名走另一 API）。
///
/// # Safety
///
/// 同 `pa_module_setconst`，另：`sig` 按 `AB-51` 契约可读。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_module_addfunction(
    state: *mut pa_state,
    module: *mut c_void,
    name: *const c_char,
    function: host::PaHostFn,
    sig: *const host::pa_sig,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if let Err(code) = module_edit_gate(state, module) {
            return code;
        }
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        if !simple_identifier(&text) {
            return status::PA_ERR_INVALID;
        }
        // AB-25：禁止无名签名的宿主函数。
        // SAFETY: 调用方按契约给出 sig。
        let Some(signature) = (unsafe { host::read_signature(sig) }) else {
            return status::PA_ERR_INVALID;
        };
        // **宿主模块的完整点分名**（task-6／缺口2：`__module__` 要报**所在模块**，
        // 子模块取 `parent.child` —— 与 `sys.modules` 的键同一口径）。
        let module_full_name = host_module_record(state, module)
            .map(|module| module.full_name.clone())
            .expect("gate 已确认句柄有效");
        let module_object = host_module_record(state, module)
            .map(|module| module.object)
            .expect("gate 已确认句柄有效");
        let namespace = host_module_record(state, module)
            .and_then(|module| module_namespace(&state.instance, module))
            .expect("gate 已确认句柄有效");
        // **`AB-52`／M4**：字符串 `type_expr` 求值（作用域＝宿主模块命名空间：
        // 名字先查模块自己的命名空间，再 builtins/类型注册表）。
        let (typed_params, typed_ret, has_declared_types) = match evaluate_pa_sig_types(
            state,
            &signature,
            Some(namespace),
        ) {
            Ok(evaluated) => evaluated,
            Err(message) => {
                state.set_message(&message);
                return status::PA_ERR_INVALID;
            }
        };
        // SAFETY: 调用方按契约给出 sig。
        let text_signature = unsafe { host::text_signature(&state.instance, sig) };
        let created = create_host_function(state, &text, function, &signature, text_signature);
        // **来源模块**（task-6／缺口2）：`pa_module_addfunction` 装的函数如实报宿主模块名。
        state
            .instance
            .set_builtin_function_module(created, &module_full_name);
        // **`AB-78`**：注入＝向模块对象写属性的投影（`created` 的初始引用由 `host_functions`
        // 账本持有；属性写自己加一份）。
        if module_attribute_write(state, module_object, &text, created) != status::PA_OK {
            return status::PA_ERR_RUNTIME;
        }
        if has_declared_types {
            register_pa_sig_typed_signature(
                state,
                function,
                typed_params,
                typed_ret,
                signature.flags,
            );
        }
        status::PA_OK
    })
}

/// **`AB-79`**：把模块句柄对应的**模块对象**压栈（栈契约 **+1**；§12.13 #4）。
///
/// 使 C 宿主可对模块对象调用 `pa_set_object_ops`／`pa_setfield` 等普通对象 API（`AB-75` 模块态）。
/// `module` 必须是本实例 `pa_add_host_module`／`pa_module_addsubmodule` 交回的句柄，否则
/// `PA_ERR_INVALID`（`AB-22`）；同一句柄可多次上栈。
///
/// # Safety
///
/// `state`／`module` 按 `AB-67` 契约；`state` 存活。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushmodule(state: *mut pa_state, module: *mut c_void) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(record) = host_module_record(state, module) else {
            state.set_message("`AB-79`：模块句柄无效（只认本实例交回的模块）");
            return status::PA_ERR_INVALID;
        };
        let object = record.object;
        // 模块对象由模块记录持有；栈要自己那份。
        // SAFETY: object 由 host_modules 账本持有，实例存活期内有效。
        unsafe { state.instance.incref_object(object.as_ptr()) };
        state.stack.push_owned(object)
    })
}

/// **`AB-67`**：`pa_module_addsubmodule(st, parent, name, pa_module *out)` —— 在已有宿主模块下建
/// **子模块**（树形命名空间）：登记 `sys.modules["<parent>.<name>"]`、挂到父模块属性上 ✓。
/// `import myapp.api`／`from myapp.api import f` 都靠这两步 ✓。
///
/// # Safety
///
/// 同 `pa_add_host_module`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_module_addsubmodule(
    state: *mut pa_state,
    parent: *mut c_void,
    name: *const c_char,
    out: *mut *mut c_void,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if let Err(code) = module_edit_gate(state, parent) {
            return code;
        }
        if out.is_null() {
            return status::PA_ERR_INVALID;
        }
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        if !simple_identifier(&text) {
            return status::PA_ERR_INVALID;
        }
        let (parent_object, parent_name) = host_module_record(state, parent)
            .map(|module| (module.object, module.full_name.clone()))
            .expect("gate 已确认句柄有效");
        let full_name = format!("{parent_name}.{text}");
        let Some(modules) = state.instance.modules() else {
            return status::PA_ERR_RUNTIME;
        };
        if state.instance.dict_get(modules, &full_name).is_some() {
            state.set_message(&format!("`AB-67`：模块 `{full_name}` 已存在（禁止覆盖）"));
            return status::PA_ERR_INVALID;
        }
        let (object, namespace) = new_host_module(&state.instance, &full_name);
        // ① `sys.modules[<full>] = 子模块`；② 父模块属性 `<name> = 子模块`
        // （`AB-78`：② 是"向模块对象写属性"的统一投影）。
        state.instance.dict_set(modules, &full_name, object);
        if module_attribute_write(state, parent_object, &text, object) != status::PA_OK {
            return status::PA_ERR_RUNTIME;
        }
        let _ = namespace;
        state.host_modules.push(Box::new(HostModule {
            object,
            full_name,
        }));
        let handle = state
            .host_modules
            .last_mut()
            .expect("刚 push 过")
            .as_mut() as *mut HostModule as *mut c_void;
        // SAFETY: out 可写（上面检查过）。
        unsafe { *out = handle };
        status::PA_OK
    })
}

// ---- `AB-69`：宿主函数签名（`pa_type_expr` 句柄版）-----------------------------------------------

/// `pa_type_expr` 的**指针版边界**（`catch_unwind`；panic ⇒ `NULL` ＋ 实例消息，`AB-26` 同一口径）。
fn boundary_ty<F>(state: *mut pa_state, body: F) -> *mut c_void
where
    F: FnOnce() -> *mut c_void,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(pointer) => pointer,
        Err(_) => {
            // SAFETY: state 由调用方按契约给出；`NULL` 时只返回 NULL。
            if let Some(state) = unsafe { state.as_mut() } {
                state.set_message("`pa_type_expr` 构造期间发生内部 panic（AB-26 边界已接住）");
            }
            core::ptr::null_mut()
        }
    }
}

/// 解析一个 `pa_type_expr` 句柄（**只认本实例建过的** ✓：不 deref 任意宿主指针）。
fn ty_handle<'a>(state: &'a pa_state, handle: *mut c_void) -> Option<&'a host_signature::TyExpr> {
    if handle.is_null() {
        return None;
    }
    state
        .host_tys
        .iter()
        .find(|ty| core::ptr::addr_of!(***ty) as *const host_signature::TyExpr as *mut c_void == handle)
        .map(|ty| ty.as_ref())
}

/// 把一个类型表达式登记进实例并交出不透明句柄。
fn push_ty(state: &mut pa_state, expression: host_signature::TyExpr) -> *mut c_void {
    state.host_tys.push(Box::new(expression));
    state
        .host_tys
        .last_mut()
        .expect("刚 push 过")
        .as_mut() as *mut host_signature::TyExpr as *mut c_void
}

/// `pa_type_expr` 构造的统一前置（诊断实例 ⇒ `NULL`）。返回 `true` 表示可以继续。
fn ty_gate(state: &pa_state) -> bool {
    !state.diagnostic
}

/// 具名类型解析：先查**运行时类型注册表**（内建名，如 `int`／`list`），再查**模块全局**（宿主类型
/// 由 `pa_newtype` 注册时同时进了全局 ✓）。**解析时机＝声明签名时** ⇒ 宿主必须先注册类型再声明签名 ✓。
fn resolve_named_type(state: &pa_state, name: &str) -> Option<NonNull<pyawa_core::TypeObject>> {
    if let Some(ty) = state.instance.type_named(name) {
        return Some(ty);
    }
    let value = state.instance.dict_get(state.globals, name)?;
    state.instance.as_type(value)
}

/// `pa_type_expr pa_type_expr_runtime_tag(pa_state *state, int tag)`：`AB-63` 的运行时标签。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_runtime_tag(state: *mut pa_state, tag: i32) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        if !(stack::tag::PA_TNIL..=stack::tag::PA_TBYTES).contains(&tag) {
            state.set_message("`pa_type_expr_runtime_tag`：tag 不在 `AB-63` 的取值域（0..=8）");
            return core::ptr::null_mut();
        }
        push_ty(state, host_signature::TyExpr::RuntimeTag(tag))
    })
}

/// `pa_type_expr pa_type_expr_named(pa_state *state, const char *name)`：具名类型（**同一性＝类型对象**）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_named(
    state: *mut pa_state,
    name: *const c_char,
) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            state.set_message("`pa_type_expr_named`：name 不是合法 UTF-8 C 串");
            return core::ptr::null_mut();
        };
        let Some(ty) = resolve_named_type(state, &text) else {
            state.set_message(&format!(
                "`pa_type_expr_named`：找不到类型 `{text}`（内置类型可由运行时解析；宿主类型须先 `pa_newtype`）"
            ));
            return core::ptr::null_mut();
        };
        push_ty(state, host_signature::TyExpr::Named(ty))
    })
}

/// 读一个 `pa_type_expr` 句柄并 **clone** 出来（构造复合类型时用；句柄仍归实例所有 ✓）。
fn clone_ty(state: &pa_state, handle: *mut c_void, what: &str) -> Option<host_signature::TyExpr> {
    let Some(expression) = ty_handle(state, handle) else {
        return None;
    };
    let _ = what;
    Some(expression.clone())
}

/// `pa_type_expr pa_type_expr_list_of(pa_state *state, pa_type_expr elem)`：`list[T]`（边界只核 list 身份，`TS-35`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_list_of(state: *mut pa_state, elem: *mut c_void) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        let Some(elem) = clone_ty(state, elem, "elem") else {
            state.set_message("`pa_type_expr_list_of`：elem 句柄无效");
            return core::ptr::null_mut();
        };
        push_ty(state, host_signature::TyExpr::ListOf(Box::new(elem)))
    })
}

/// `pa_type_expr pa_type_expr_dict_of(pa_state *state, pa_type_expr k, pa_type_expr v)`：`dict[K, V]`（只核 dict 身份）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_dict_of(
    state: *mut pa_state,
    key: *mut c_void,
    value: *mut c_void,
) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        let Some(key) = clone_ty(state, key, "k") else {
            state.set_message("`pa_type_expr_dict_of`：k 句柄无效");
            return core::ptr::null_mut();
        };
        let Some(value) = clone_ty(state, value, "v") else {
            state.set_message("`pa_type_expr_dict_of`：v 句柄无效");
            return core::ptr::null_mut();
        };
        push_ty(
            state,
            host_signature::TyExpr::DictOf(Box::new(key), Box::new(value)),
        )
    })
}

/// `pa_type_expr pa_type_expr_optional(pa_state *state, pa_type_expr t)`：`T?`（`None` 或 `T`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_optional(state: *mut pa_state, inner: *mut c_void) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        let Some(inner) = clone_ty(state, inner, "t") else {
            state.set_message("`pa_type_expr_optional`：t 句柄无效");
            return core::ptr::null_mut();
        };
        push_ty(state, host_signature::TyExpr::Optional(Box::new(inner)))
    })
}

/// 从 `const pa_type_expr *` 读一段句柄（`n == 0` ⇒ 空；`NULL` 配 `n > 0` ⇒ `None`）。
unsafe fn read_ty_array(
    state: &pa_state,
    handles: *const *mut c_void,
    count: usize,
) -> Option<Vec<host_signature::TyExpr>> {
    if count == 0 {
        return Some(Vec::new());
    }
    if handles.is_null() {
        return None;
    }
    let mut expressions = Vec::with_capacity(count);
    for index in 0..count {
        // SAFETY: 调用方保证数组可读 count 个指针。
        let handle = unsafe { *handles.add(index) };
        expressions.push(clone_ty(state, handle, "元素")?);
    }
    Some(expressions)
}

/// `pa_type_expr pa_type_expr_union(pa_state *state, const pa_type_expr *ts, size_t n)`：`T | U | …`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_union(
    state: *mut pa_state,
    members: *const *mut c_void,
    count: usize,
) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        // SAFETY: 调用方按 `n` 给出数组。
        let Some(members) = (unsafe { read_ty_array(state, members, count) }) else {
            state.set_message("`pa_type_expr_union`：成员句柄无效（或 NULL 配 n>0）");
            return core::ptr::null_mut();
        };
        if members.is_empty() {
            state.set_message("`pa_type_expr_union`：至少要有 1 个成员");
            return core::ptr::null_mut();
        }
        push_ty(state, host_signature::TyExpr::Union(members))
    })
}

/// `pa_type_expr pa_type_expr_callable(pa_state *state, const pa_type_expr *params, size_t n, pa_type_expr ret)`：`Callable[[…], R]`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_callable(
    state: *mut pa_state,
    params: *const *mut c_void,
    count: usize,
    ret: *mut c_void,
) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        // SAFETY: 调用方按 `n` 给出数组。
        let Some(params) = (unsafe { read_ty_array(state, params, count) }) else {
            state.set_message("`pa_type_expr_callable`：形参句柄无效");
            return core::ptr::null_mut();
        };
        let Some(ret) = clone_ty(state, ret, "ret") else {
            state.set_message("`pa_type_expr_callable`：返回类型句柄无效");
            return core::ptr::null_mut();
        };
        push_ty(
            state,
            host_signature::TyExpr::Callable {
                params,
                ret: Box::new(ret),
            },
        )
    })
}

/// `pa_type_expr pa_type_expr_var(pa_state *state, const char *name)`：类型变量 `T`（配 `tparams`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_var(state: *mut pa_state, name: *const c_char) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            state.set_message("`pa_type_expr_var`：name 不是合法 UTF-8 C 串");
            return core::ptr::null_mut();
        };
        if !simple_identifier(&text) {
            state.set_message("`pa_type_expr_var`：类型变量名必须是简单标识符");
            return core::ptr::null_mut();
        }
        push_ty(state, host_signature::TyExpr::Var(text))
    })
}

/// `pa_type_expr pa_type_expr_apply(pa_state *state, pa_type_expr base, const pa_type_expr *args, size_t n)`：宿主泛型
/// `Base[Args…]`；**边界只核基底**（擦除类型身份，`TS-35` ✓）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_apply(
    state: *mut pa_state,
    base: *mut c_void,
    args: *const *mut c_void,
    count: usize,
) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        let Some(base) = clone_ty(state, base, "base") else {
            state.set_message("`pa_type_expr_apply`：base 句柄无效");
            return core::ptr::null_mut();
        };
        // SAFETY: 调用方按 `n` 给出数组。
        let Some(args) = (unsafe { read_ty_array(state, args, count) }) else {
            state.set_message("`pa_type_expr_apply`：类型实参句柄无效");
            return core::ptr::null_mut();
        };
        push_ty(state, host_signature::TyExpr::Apply(Box::new(base), args))
    })
}

/// `int pa_func_set_signature(pa_state *state, pa_host_fn function, const pa_type_expr *params, size_t nparams,
/// pa_type_expr ret, const pa_type_expr *tparams, size_t ntparams, unsigned flags)`：**给已注册的宿主函数声明签名**。
///
/// 口径（`SPEC-c-abi` `AB-69`）：
/// * 形状 v1：**带 `state` 参数**（签名按实例存 ✓；用户草案里的无 `state` 版无法满足 `AB-64`）；
///   返回 `int` 状态码（`AB-19`），构造失败经 `pa_errmsg` 说明；
/// * **与函数同一时刻给**：必须在该函数**注册之后、任何执行之前**（注册时记下执行序号；声明时
///   序号必须未变）⇒ 晚声明 ⇒ `PA_ERR_INVALID`；
/// * `params` 与注册时的 `pa_sig.nparams` **一一对应**（类型只在 `pa_type_expr` 里；可选／变参的
///   **个数**语义仍由 `pa_sig` 的 `flags` 表达 ✓）；`flags` v1 保留（必须 0）；
/// * 不声明 ＝ 未标注 ⇒ 不检查（与今天一致 ✓）。
///
/// # Safety
///
/// `state` 存活；`function` 是本实例注册过的 C 函数；`params`／`tparams` 按 `n` 给出句柄数组；
/// 所有句柄都必须是本实例建过的 `pa_type_expr`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_func_set_signature(
    state: *mut pa_state,
    function: host::PaHostFn,
    params: *const *mut c_void,
    nparams: usize,
    ret: *mut c_void,
    tparams: *const *mut c_void,
    ntparams: usize,
    flags: u32,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if state.diagnostic {
            return status::PA_ERR_ABI;
        }
        if state.in_host_callback {
            state.set_message("`AB-69`：宿主函数回调内部不能声明签名（setup／调用之间才行）");
            return status::PA_ERR_INVALID;
        }
        if flags != 0 {
            state.set_message("`AB-69`：`flags` v1 保留，必须为 0");
            return status::PA_ERR_INVALID;
        }
        // 已注册过？同时取注册时的形参个数／名字（用于一一对应校验）。
        let mut found: Option<(String, usize)> = None;
        for header in &state.host_functions {
            // SAFETY: host_functions 只存本实例的宿主函数对象。
            let host = unsafe { &*header.as_ptr().cast::<host::HostFunction>() };
            if same_host_function(host.function_pointer(), function) {
                found = Some((host.host_name().to_owned(), host.arity()));
                break;
            }
        }
        let Some((name, arity)) = found else {
            state.set_message("`AB-69`：该 C 函数没有在本实例注册过（先 `pa_register`／`pa_module_addfunction`）");
            return status::PA_ERR_INVALID;
        };
        // "同一时刻给"：注册时的执行序号必须仍是当前序号（注册后还没跑过脚本）。
        let mut seen = false;
        for (registered, serial) in &state.host_function_serials {
            if same_host_function(*registered, function) {
                seen = true;
                if *serial != state.exec_serial {
                    state.set_message(&format!(
                        "`AB-69`：宿主函数 `{name}` 的签名必须在注册后、任何执行之前声明（已错过窗口）"
                    ));
                    return status::PA_ERR_INVALID;
                }
            }
        }
        if !seen {
            state.set_message("`AB-69`：宿主函数注册序号缺失（内部不一致）");
            return status::PA_ERR_RUNTIME;
        }
        if nparams != arity {
            state.set_message(&format!(
                "`AB-69`：`nparams`={nparams} 与注册时 `pa_sig.nparams`={arity} 不一致（类型只在 pa_type_expr 里）"
            ));
            return status::PA_ERR_INVALID;
        }
        // SAFETY: 调用方按 `nparams` 给出数组。
        let Some(params) = (unsafe { read_ty_array(state, params, nparams) }) else {
            state.set_message("`AB-69`：形参类型句柄无效");
            return status::PA_ERR_INVALID;
        };
        let ret = if ret.is_null() {
            None
        } else {
            let Some(ret) = clone_ty(state, ret, "ret") else {
                state.set_message("`AB-69`：返回类型句柄无效");
                return status::PA_ERR_INVALID;
            };
            Some(ret)
        };
        // SAFETY: 调用方按 `ntparams` 给出数组。
        let Some(tparams) = (unsafe { read_ty_array(state, tparams, ntparams) }) else {
            state.set_message("`AB-69`：类型变量句柄无效");
            return status::PA_ERR_INVALID;
        };
        let mut variable_names = Vec::with_capacity(tparams.len());
        for expression in &tparams {
            let host_signature::TyExpr::Var(name) = expression else {
                state.set_message("`AB-69`：`tparams` 里的句柄必须是 `pa_type_expr_var` 建的");
                return status::PA_ERR_INVALID;
            };
            variable_names.push(name.clone());
        }
        // 同一 C 函数至多一条签名；重复声明（仍在窗口内）⇒ 覆盖（宿主可改主意，窗口规则仍守 ✓）。
        state
            .host_typed_signatures
            .retain(|signature| !same_host_function(signature.function, function));
        state
            .host_typed_signatures
            .push(host_signature::TypedSignature {
                function,
                params,
                ret,
                tparams: variable_names,
                flags,
            });
        status::PA_OK
    })
}

/// **`AB-75`**：给任意对象（类型／实例／模块）装**统一协议钩子** `pa_object_ops`。
///
/// `object_index` 是**栈索引**（`AB-9`，**不消耗**）；`ops == NULL` ⇒ 清除（回到"不派发"）。
/// 每对象一份（类型态与实例态互为独立键；类型态是该类型所有实例的默认，实例态覆盖之）。
/// 回调在注册时**按自带尺寸拷贝**（宿主无需保活）；失败 ⇒ `PA_ERR_INVALID`（`AB-22`）。
///
/// # Safety
///
/// `ops` 要么 `NULL`、要么指向宿主按 `pa.h` 布局给出的 `pa_object_ops`（自带尺寸，界读 `AB-43`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_set_object_ops(
    state: *mut pa_state,
    object_index: i32,
    ops: *const host::pa_type_ops,
) -> i32 {
    boundary(|| unsafe { set_object_ops_impl(state, object_index, ops, false) })
}

/// **`AB-73`**：`pa_set_type_ops` 是 [`pa_set_object_ops`] 的**类型版便捷投影**（`AB-78` 的
/// 等价测试对象）：语义完全等价，只额外要求目标是 `pa_newtype` 注册的宿主类型（历史契约）。
///
/// # Safety
///
/// 同 [`pa_set_object_ops`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_set_type_ops(
    state: *mut pa_state,
    type_index: i32,
    ops: *const host::pa_type_ops,
) -> i32 {
    boundary(|| unsafe { set_object_ops_impl(state, type_index, ops, true) })
}

/// `pa_set_object_ops`／`pa_set_type_ops` 的公共实现（`require_type` 区分投影的类型限定）。
unsafe fn set_object_ops_impl(
    state: *mut pa_state,
    index: i32,
    ops: *const host::pa_type_ops,
    require_type: bool,
) -> i32 {
    let state = state_or!(state);
    let Some(slot) = state.stack.get(index) else {
        state.set_message("`AB-75`：栈索引越界");
        return status::PA_ERR_INVALID;
    };
    if require_type {
        if !state.instance.is_type_object(slot.object) {
            state.set_message("`AB-73`：`type_index` 不是类型对象");
            return status::PA_ERR_INVALID;
        }
        let ty = slot.object.cast::<pyawa_core::TypeObject>();
        // SAFETY: 刚判过是类型对象，且由注册表持有。
        if !unsafe { ty.as_ref() }.is_host_layout() {
            state.set_message("`AB-73`：该类型不是 `pa_newtype` 注册的宿主类型");
            return status::PA_ERR_INVALID;
        }
    }
    // SAFETY: 调用方按契约给出 ops 指针。
    let read = match unsafe { host::read_type_ops(ops) } {
        Ok(read) => read,
        Err(()) => {
            state.set_message("`AB-75`：`pa_object_ops.size` 盖不住 `size` 字段");
            return status::PA_ERR_INVALID;
        }
    };
    match read {
        // `NULL` ⇒ 清空（旧记录留在账本里，随实例释放）。
        None => state.instance.set_object_ops(slot.object, None),
        Some(ops) => {
            let record = Box::new(ObjectOpsRecord { state, ops });
            // `Box` 内容稳定 ⇒ token 在实例销毁前有效（记录由 `object_ops` 账本持有）。
            let token = (&*record as *const ObjectOpsRecord) as usize;
            state.object_ops.push(record);
            let host_ops = pyawa_core::HostObjectOps {
                getattr: ops
                    .getattr_fn
                    .map(|_| host_object_getattr as pyawa_core::HostObjectGetAttr),
                setattr: ops
                    .setattr_fn
                    .map(|_| host_object_setattr as pyawa_core::HostObjectSetAttr),
                await_fn: ops
                    .await_fn
                    .map(|_| host_object_await as pyawa_core::HostObjectAwait),
                await_cancel: ops
                    .await_cancel_fn
                    .map(|_| host_object_await_cancel as pyawa_core::HostObjectAwaitCancel),
                token,
            };
            state.instance.set_object_ops(slot.object, Some(host_ops));
        }
    }
    status::PA_OK
}

/// **`AB-88`** 的 `await` 槽实现：取宿主 token；`PA_OK` 且写 token ⇒ `Some`。
unsafe fn host_object_await(
    pointer: *mut Header,
    instance: &Instance,
    token: usize,
) -> Result<Option<u64>, pyawa_core::ExecError> {
    // SAFETY: 调用方保证 pointer 是存活对象。
    let object = unsafe { NonNull::new_unchecked(pointer) };
    // SAFETY: 对象存活 ⇒ 类型对象由注册表持有。
    let ty = unsafe { object.as_ref() }.ty();
    let info = unsafe { ty.as_ref() };
    // SAFETY: token 只由本模块写入，记录由 `pa_state.object_ops` 持有到实例销毁。
    let record = unsafe { &*(token as *const ObjectOpsRecord) };
    let Some(await_fn) = record.ops.await_fn else {
        return Ok(None);
    };
    let Some(state) = NonNull::new(record.state) else {
        return Ok(None);
    };
    let payload = if info.payload_size() == 0 {
        core::ptr::null_mut()
    } else {
        // SAFETY: 宿主载荷由 VM 分配（`AB-58`），偏移由类型给出。
        unsafe {
            pointer
                .cast::<u8>()
                .add(info.payload_offset())
                .cast::<core::ffi::c_void>()
        }
    };
    let mut token_out: u64 = 0;
    // SAFETY: state 由记录持有、实例存活；回调契约见 `pa.h`。
    let code = unsafe {
        await_fn(
            state.as_ptr(),
            payload,
            record.ops.context,
            &mut token_out,
        )
    };
    match code {
        status::PA_OK => Ok(Some(token_out)),
        status::PA_ERR_NOTFOUND => Ok(None),
        _ => Err(raise_runtime(
            instance,
            "宿主 await 回调返回非 PA_OK（`AB-88`）",
        )),
    }
}

/// **`AB-89`** 的取消槽实现。
unsafe fn host_object_await_cancel(
    pointer: *mut Header,
    instance: &Instance,
    token: usize,
    reason: i32,
) -> Result<(), pyawa_core::ExecError> {
    // SAFETY: 调用方保证 pointer 是存活对象。
    let object = unsafe { NonNull::new_unchecked(pointer) };
    // SAFETY: 对象存活 ⇒ 类型对象由注册表持有。
    let ty = unsafe { object.as_ref() }.ty();
    let info = unsafe { ty.as_ref() };
    // SAFETY: token 只由本模块写入，记录由 `pa_state.object_ops` 持有到实例销毁。
    let record = unsafe { &*(token as *const ObjectOpsRecord) };
    let Some(cancel) = record.ops.await_cancel_fn else {
        return Ok(());
    };
    let Some(state) = NonNull::new(record.state) else {
        return Ok(());
    };
    let payload = if info.payload_size() == 0 {
        core::ptr::null_mut()
    } else {
        // SAFETY: 同上。
        unsafe {
            pointer
                .cast::<u8>()
                .add(info.payload_offset())
                .cast::<core::ffi::c_void>()
        }
    };
    // SAFETY: 同上。
    unsafe { cancel(state.as_ptr(), payload, record.ops.context, reason) };
    instance.retain(instance.singletons().none());
    Ok(())
}

/// **`AB-73`** 的 `getattr` 回退槽实现：把宿主回调接到 VM 的属性通道上。
///
/// 契约：回调 `PA_OK` ⇒ 恰好压入一个值（VM 弹出并作为属性值）；`PA_ERR_NOTFOUND` ⇒
/// `Ok(None)`（VM 继续默认）；其它 ⇒ 脚本可捕获的 `RuntimeError`（**不静默回退**）。
///
/// # Safety
///
/// 槽位契约见 `pyawa_core::HostGetAttrFn`。
unsafe fn host_object_getattr(
    pointer: *mut Header,
    name: &str,
    instance: &Instance,
    token: usize,
) -> Result<Option<NonNull<Header>>, pyawa_core::ExecError> {
    // SAFETY: 调用方保证 pointer 是存活对象。
    let object = unsafe { NonNull::new_unchecked(pointer) };
    // SAFETY: 对象存活 ⇒ 类型对象由注册表持有。
    let ty = unsafe { object.as_ref() }.ty();
    let info = unsafe { ty.as_ref() };
    // SAFETY: 非 0 的 token 只由本模块写入，且记录由 `pa_state.object_ops` 持有到实例销毁。
    let record = unsafe { &*(token as *const ObjectOpsRecord) };
    let Some(getattr_fn) = record.ops.getattr_fn else {
        return Ok(None);
    };
    let Some(mut state) = NonNull::new(record.state) else {
        return Ok(None);
    };
    let payload = if info.payload_size() == 0 {
        core::ptr::null_mut()
    } else {
        // SAFETY: 宿主载荷由 VM 分配（`AB-58`），偏移由类型给出。
        unsafe {
            pointer
                .cast::<u8>()
                .add(info.payload_offset())
                .cast::<core::ffi::c_void>()
        }
    };
    let c_name = CString::new(name).map_err(|_| {
        raise_runtime(
            instance,
            "宿主属性回调的名字里有 NUL（`AB-73`）",
        )
    })?;
    // SAFETY: state 由记录持有、实例存活。
    let before = unsafe { state.as_ref() }.stack.len();
    // SAFETY: `record.state` 是创建该类型的实例；回调契约见 `pa.h`。
    let code = unsafe {
        getattr_fn(
            state.as_ptr(),
            payload,
            c_name.as_ptr(),
            name.len(),
            record.ops.context,
        )
    };
    // SAFETY: state 由记录持有、实例存活。
    let state_ref = unsafe { state.as_mut() };
    match code {
        status::PA_OK => {
            let after = state_ref.stack.len();
            if after != before + 1 {
                // 栈纪律被破坏：把多压的值收掉，再如实报错（不静默）。
                while state_ref.stack.len() > before {
                    if let Some(extra) = state_ref.stack.pop_slot() {
                        if extra.owned {
                            // SAFETY: 槽位持有这份引用。
                            unsafe {
                                state_ref.instance.release_object(extra.object.as_ptr())
                            };
                        }
                    }
                }
                return Err(raise_runtime(
                    instance,
                    "宿主属性回调返回 `PA_OK` 但压栈个数不是 1（`AB-73`）",
                ));
            }
            let Some(slot) = state_ref.stack.pop_slot() else {
                return Err(raise_runtime(
                    instance,
                    "宿主属性回调返回 `PA_OK` 但没有值（`AB-73`）",
                ));
            };
            if !slot.owned {
                // SAFETY: 借用槽位；交回给调用方前要持有。
                unsafe { state_ref.instance.incref_object(slot.object.as_ptr()) };
            }
            // **`AB-73` 绑定**：`getattr_fn` 返回的是**宿主函数对象** ⇒ 包成绑定方法
            // （实例自动作第一个实参）。`pa_sig` 因此**含 `self`**；显式 `obj.m(obj, x)` 会多传
            // 一个实参 ⇒ 实参个数/边界检查如实报错（不做双形态猜测）。
            // SAFETY: slot.object 是从栈上弹出的存活对象。
            let value_type = unsafe { slot.object.as_ref() }.ty();
            if let Some(host_function_type) = state_ref.host_function_type {
                if value_type == host_function_type {
                    let method_type = match state_ref.host_bound_method_type {
                        Some(method_type) => method_type,
                        None => {
                            let method_type = state_ref.instance.new_type(
                                "host_bound_method",
                                core::mem::size_of::<host::HostBoundMethod>(),
                                pyawa_core::Slots::new(host_bound_method_dealloc)
                                    .with_traverse(host_bound_method_traverse)
                                    .with_clear(host_bound_method_clear)
                                    .with_call(host_bound_method_call),
                            );
                            state_ref.host_bound_method_type = Some(method_type);
                            method_type
                        }
                    };
                    // SAFETY: object 是当前存活实例，先持有一份交给绑定方法。
                    unsafe { state_ref.instance.incref_object(object.as_ptr()) };
                    let bound = state_ref.instance.alloc(host::HostBoundMethod::new(
                        method_type,
                        slot.object,
                        object,
                        state.as_ptr(),
                    ));
                    return Ok(Some(bound.into_raw().cast::<Header>()));
                }
            }
            Ok(Some(slot.object))
        }
        status::PA_ERR_NOTFOUND => Ok(None),
        other => Err(raise_runtime(
            instance,
            &format!("宿主属性回调失败（状态码 {other}；`AB-73`）"),
        )),
    }
}

/// **`AB-73`** 绑定方法对象（`HostBoundMethod`）的 `dealloc`：只释放载荷本身。
///
/// # Safety
///
/// 槽位契约见 `pyawa_core::Slots`。
unsafe fn host_bound_method_dealloc(ptr: *mut Header) {
    // 子引用由 `clear` 释放（`OM-14`／`OM-20` 的分工）。
    unsafe { pyawa_core::free_fixed_layout(ptr) };
}

unsafe fn host_bound_method_traverse(
    ptr: *mut Header,
    visit: &mut dyn FnMut(*mut Header),
) {
    // SAFETY: 调用方保证 ptr 是本类型的存活对象。
    let method = unsafe { &*ptr.cast::<host::HostBoundMethod>() };
    visit(method.function().as_ptr());
    visit(method.receiver().as_ptr());
}

unsafe fn host_bound_method_clear(ptr: *mut Header, instance: &Instance) {
    // SAFETY: 同上。
    let method = unsafe { &*ptr.cast::<host::HostBoundMethod>() };
    // SAFETY: 两份引用都由本对象持有。
    unsafe {
        instance.release_object(method.function().as_ptr());
        instance.release_object(method.receiver().as_ptr());
    }
}

/// **`AB-73`**：绑定方法的 `call` 槽——把接收者前插到实参表，再走宿主函数的调用路径
/// （边界检查看到的正是 `pa_sig` 声明的完整形参，含 `self`）。
///
/// # Safety
///
/// 契约见 `pyawa_core::CallFn`。
unsafe fn host_bound_method_call(
    ptr: *mut Header,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
    instance: &Instance,
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    // SAFETY: 调用方保证 ptr 是本类型的存活对象。
    let method = unsafe { &*ptr.cast::<host::HostBoundMethod>() };
    let mut combined: Vec<NonNull<Header>> = Vec::with_capacity(args.len() + 1);
    combined.push(method.receiver());
    combined.extend_from_slice(args);
    // SAFETY: 函数对象由本对象持有、存活；`combined` 借用视图。
    unsafe {
        host_function_call(
            method.function().as_ptr(),
            None,
            &combined,
            kwargs,
            instance,
        )
    }
}

/// **`AB-73`** 的 `setattr` 回退槽实现：值以**借用**槽压栈（`value_index = -1`），
/// 回调**不消耗**它；`PA_OK` ⇒ 宿主已处理（VM 归还传入值的那份引用）；`PA_ERR_NOTFOUND` ⇒
/// 未处理（VM 继续默认写）；其它 ⇒ 脚本可捕获 `RuntimeError`（**不静默回退**）。
///
/// # Safety
///
/// 槽位契约见 `pyawa_core::HostSetAttrFn`。
unsafe fn host_object_setattr(
    pointer: *mut Header,
    name: &str,
    value: Option<NonNull<Header>>,
    instance: &Instance,
    token: usize,
) -> Result<bool, pyawa_core::ExecError> {
    // `AB-73` 没有 delete 回调（`__delattr__` 不在本层）⇒ 删除原样交回默认。
    let Some(value) = value else {
        return Ok(false);
    };
    // SAFETY: 调用方保证 pointer 是存活对象。
    let object = unsafe { NonNull::new_unchecked(pointer) };
    // SAFETY: 对象存活 ⇒ 类型对象由注册表持有。
    let ty = unsafe { object.as_ref() }.ty();
    let info = unsafe { ty.as_ref() };
    // SAFETY: 同 getattr 钩子（记录由 `pa_state.object_ops` 持有到实例销毁）。
    let record = unsafe { &*(token as *const ObjectOpsRecord) };
    let Some(setattr_fn) = record.ops.setattr_fn else {
        return Ok(false);
    };
    let Some(mut state) = NonNull::new(record.state) else {
        return Ok(false);
    };
    let payload = if info.payload_size() == 0 {
        core::ptr::null_mut()
    } else {
        // SAFETY: 宿主载荷由 VM 分配（`AB-58`），偏移由类型给出。
        unsafe {
            pointer
                .cast::<u8>()
                .add(info.payload_offset())
                .cast::<core::ffi::c_void>()
        }
    };
    // SAFETY: state 由记录持有、实例存活。
    let state_ref = unsafe { state.as_mut() };
    let c_name = CString::new(name).map_err(|_| {
        raise_runtime(instance, "宿主属性回调的名字里有 NUL（`AB-73`）")
    })?;
    let before = state_ref.stack.len();
    // 值以**借用**槽压栈（回调不得消耗，`AB-9`／`AB-15`）。
    if state_ref.stack.push_borrowed(value) != status::PA_OK {
        return Err(raise_runtime(instance, "宿主属性回调的栈已满（`AB-73`）"));
    }
    // SAFETY: 回调契约见 `pa.h`。
    let code = unsafe {
        setattr_fn(
            state.as_ptr(),
            payload,
            c_name.as_ptr(),
            name.len(),
            -1,
            record.ops.context,
        )
    };
    // 恢复栈：回调只许读 `-1`，不许压/弹（多出来的按持有释放；被弹掉 ⇒ 宿主违约，如实报错）。
    if state_ref.stack.len() < before + 1 {
        return Err(raise_runtime(
            instance,
            "宿主属性回调弹掉了栈上的值（`AB-73`）",
        ));
    }
    while state_ref.stack.len() > before {
        if let Some(extra) = state_ref.stack.pop_slot() {
            if extra.owned {
                // SAFETY: 槽位持有这份引用。
                unsafe { state_ref.instance.release_object(extra.object.as_ptr()) };
            }
        }
    }
    match code {
        status::PA_OK => Ok(true),
        status::PA_ERR_NOTFOUND => Ok(false),
        other => Err(raise_runtime(
            instance,
            &format!("宿主属性回调失败（状态码 {other}；`AB-73`）"),
        )),
    }
}

/// 造一条**脚本侧可捕获**的 `RuntimeError`（`AB-73` 的"不得静默回退"落点）。
fn raise_runtime(instance: &Instance, message: &str) -> pyawa_core::ExecError {
    instance.raise_builtin_error("RuntimeError", message)
}

/// **`AB-74`**：宿主抛**带类型**的异常（`SPEC-c-abi.md` 的 `AB-74`）。
///
/// `type_index` 是**栈索引**（`AB-9`），指向一个**类型对象**（不消耗），该类型必须是
/// `BaseException` 的子类；VM 以该类型＋一个 `str` 实参（消息）**按普通构造语义**实例化并记录；
/// 成功返回 **`PA_ERR_RUNTIME`**（宿主函数应直接 `return` 它），VM 在边界处把它作为 guest 异常
/// 重抛（`except <类型>` 可捕获、traceback 不含跨边界帧）。非法 `type_index`／非异常类型／
/// 非 UTF-8 消息 ⇒ `PA_ERR_INVALID`（`AB-22`）。
///
/// # Safety
///
/// `msg` 要么 `NULL`、要么可读 `len` 字节（`len < 0` ⇒ 以 NUL 结尾计长）；`state` 按 `AB-57`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_raise_host_exception(
    state: *mut pa_state,
    type_index: i32,
    msg: *const c_char,
    len: isize,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(slot) = state.stack.get(type_index) else {
            state.set_message("`AB-74`：`type_index` 越界");
            return status::PA_ERR_INVALID;
        };
        if !state.instance.is_type_object(slot.object) {
            state.set_message("`AB-74`：`type_index` 不是类型对象");
            return status::PA_ERR_INVALID;
        }
        let ty = slot.object.cast::<pyawa_core::TypeObject>();
        let Some(base_exception) = state.instance.type_named("BaseException") else {
            state.set_message("`AB-74`：引导期没有 `BaseException`");
            return status::PA_ERR_RUNTIME;
        };
        if !state.instance.is_subtype(ty, base_exception) {
            state.set_message("`AB-74`：`type_index` 不是 `BaseException` 的子类");
            return status::PA_ERR_INVALID;
        }
        // 消息：`NULL` ⇒ 空串；`len < 0` ⇒ 以 NUL 结尾计长；否则恰好 `len` 字节（UTF-8）。
        let message = if msg.is_null() {
            String::new()
        } else if len < 0 {
            // SAFETY: 调用方保证 NUL 结尾。
            match unsafe { host::read_c_string(msg, 4096) } {
                Some(text) => text,
                None => {
                    state.set_message("`AB-74`：`msg` 超长或非法");
                    return status::PA_ERR_INVALID;
                }
            }
        } else {
            // SAFETY: 调用方保证至少 len 字节可读。
            let bytes = unsafe { core::slice::from_raw_parts(msg.cast::<u8>(), len as usize) };
            match String::from_utf8(bytes.to_vec()) {
                Ok(text) => text,
                Err(_) => {
                    state.set_message("`AB-74`：`msg` 不是合法 UTF-8");
                    return status::PA_ERR_INVALID;
                }
            }
        };
        // 按普通构造语义实例化（`MyError(msg)`）：用户 `__init__` 抛错 ⇒ 那个异常作为 guest 异常。
        let text = state.instance.new_str(&message);
        let instantiated = pyawa_core::call_value(&state.instance, slot.object, &[text], &[]);
        // SAFETY: text 是本函数持有的新引用（call_value 借用实参）。
        unsafe { state.instance.release_object(text.as_ptr()) };
        match instantiated {
            Ok(exception) => {
                if let Some(previous) = state.host_exception.replace(exception) {
                    // SAFETY: 旧记录由本状态持有。
                    unsafe { state.instance.release_object(previous.as_ptr()) };
                }
                status::PA_ERR_RUNTIME
            }
            Err(error) => {
                // 构造失败：把构造异常也记录为宿主异常（guest 侧同样可捕获）；其它错误如实报。
                if let pyawa_core::ExecError::Raised { exception } = &error {
                    let pointer = exception.get();
                    // SAFETY: 异常存活；记录要自己一份。
                    unsafe { state.instance.incref_object(pointer.as_ptr()) };
                    if let Some(previous) = state.host_exception.replace(pointer) {
                        // SAFETY: 旧记录由本状态持有。
                        unsafe { state.instance.release_object(previous.as_ptr()) };
                    }
                    // `error` 的 Drop 归还 `Err` 那份（`pending` 槽由下一次 raise 覆盖）。
                    status::PA_ERR_RUNTIME
                } else {
                    state.set_message("`AB-74`：实例化宿主异常失败");
                    status::PA_ERR_RUNTIME
                }
            }
        }
    })
}

/// `pa_destroy(pa_state *state)`：销毁实例（`AB-57`：**释放实例本身**）。
///
/// 此后 `pa_state *` **不可用**（禁止解引用或复用），实例内全部句柄同时失效（`AB-18`）。
/// 宿主**必须**在 `pa_create` 交出实例时（哪怕状态码是 `PA_ERR_ABI`）调用它（`AB-56`）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回、且**尚未**销毁的指针（或 `NULL`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_destroy(state: *mut pa_state) -> i32 {
    boundary(|| {
        if state.is_null() {
            return status::PA_ERR_INVALID;
        }
        // SAFETY: 由调用方保证这是 pa_create 交回且尚未销毁的指针。
        let state = unsafe { &mut *state };
        // **AB-89**：销毁仍有挂起宿主 awaitable ⇒ 通知 DESTROY（然后释放实例）。
        state.instance.cancel_host_awaits(1); // PA_AWAIT_CANCEL_DESTROY
        if let Some(exception) = state.host_exception.take() {
            // SAFETY: 记录持有那份引用。
            unsafe { state.instance.release_object(exception.as_ptr()) };
        }
        drop(unsafe { Box::from_raw(state) });
        status::PA_OK
    })
}

/// `pa_interrupt(pa_state *state)`：请求中断；执行类函数随即返回 `PA_ERR_INTERRUPT`
/// （`AB-5`①；中断状态**按实例**存，`CX-3`）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_interrupt(state: *mut pa_state) -> i32 {
    boundary(|| {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return status::PA_ERR_INVALID;
        };
        if state.diagnostic {
            // `AB-56`：诊断实例只有 pa_errmsg／pa_destroy 可用
            return status::PA_ERR_ABI;
        }
        state.instance.request_interrupt();
        status::PA_OK
    })
}

/// `pa_clear_interrupt(pa_state *state)`：清掉本实例的中断请求（`AB-92`）。
///
/// 配套 `pa_interrupt`：宿主在一个任务返回 `PA_ERR_INTERRUPT` 后，清掉实例级中断，
/// 才能继续驱动同实例的其他协程（中断状态按实例存，不清会波及其他任务）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_clear_interrupt(state: *mut pa_state) -> i32 {
    boundary(|| {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return status::PA_ERR_INVALID;
        };
        if state.diagnostic {
            return status::PA_ERR_ABI;
        }
        state.instance.clear_interrupt();
        status::PA_OK
    })
}

// ---- 执行（`§15.3` 的 `pa_exec_*`；`AB-7`／`AB-60`）----

/// **`AB-60`**：`mode` 的取值域——**只有**这两个串（大小写敏感、全串匹配、**不接受别名**）。
///
/// 返回 `None` ＝ 不合法（含空串与 `NULL`，调用点返 `PA_ERR_INVALID`）。
fn exec_mode(text: &str) -> Option<Mode> {
    match text {
        "python" => Some(Mode::PurePython),
        "pyawa" => Some(Mode::Extension),
        _ => None,
    }
}

/// 读一段源码：`length < 0` ⇒ 按 NUL 结尾算（口径与 [`pa_pushstring`] 一致）。///
/// # Safety
///
/// `source` 要么是 `NULL`（且 `length <= 0`），要么指向 `length` 字节可读
/// （`length < 0` 时须 NUL 结尾）。
unsafe fn read_source(source: *const c_char, length: isize) -> Option<String> {
    let bytes: &[u8] = if source.is_null() {
        if length > 0 {
            return None;
        }
        &[]
    } else if length < 0 {
        // SAFETY: 调用方保证 NUL 结尾。
        unsafe { core::ffi::CStr::from_ptr(source) }.to_bytes()
    } else {
        // SAFETY: 调用方保证 length 字节可读。
        unsafe { core::slice::from_raw_parts(source.cast::<u8>(), length as usize) }
    };
    String::from_utf8(bytes.to_vec()).ok()
}

/// **脚本语义**：模块全局里 `__name__` 未绑定时补 `"__main__"`（`python3 -c`／脚本同款）。
///
/// 缺了它，类体序言里的 `LOAD_NAME __name__` 会报 `NameError` —— 这是 M2 对拍 harness 抓到的
/// 第一处**可观察语义缺口**（`crates/pyawa-abi/tests/conformance.rs` 的 `class_attr` 用例）。
/// 宿主自己绑过就**不覆盖**（导入系统将来会用模块真名）。
fn ensure_module_name(state: &mut pa_state) {
    let present = {
        // SAFETY: globals 由本状态持有，存活。
        let mapping = unsafe { &*state.globals.as_ptr().cast::<DictObject>() };
        mapping
            .entries()
            .iter()
            .any(|(key, _)| str_equals(&state.instance, *key, "__name__"))
    };
    if present {
        return;
    }
    let value = state.instance.new_str("__main__");
    set_global_value(state, "__name__", value);
    // `set_global_value` 给字典留了它自己那份；本函数这份要还（`OM-16`）
    // SAFETY: value 是本函数刚建的新引用。
    unsafe { state.instance.release_object(value.as_ptr()) };
}

/// **`sys.modules["__main__"]`** ✓（task-20 第 2 轮）：脚本跑之前把**脚本模块对象**登记进模块表 ✓
/// —— 命名空间**就是** `state.globals` ✓（同一份 ✓，`Lib/traceback.py` 一族要它 ✓）。
fn install_main_module(state: &mut pa_state) {
    let Some(modules) = state.instance.modules() else {
        return;
    };
    let Some(module_type) = state.instance.type_named("module") else {
        return;
    };
    // 已经在表里就不动 ✓（宿主自己绑过 `__main__` 的场合 ✓）。
    if state.instance.dict_get(modules, "__main__").is_some() {
        return;
    }
    // SAFETY: globals 由本状态持有，存活；模块对象要与它**共用**命名空间 ⇒ 自己留一份引用 ✓。
    unsafe { state.instance.incref_object(state.globals.as_ptr()) };
    let module = state
        .instance
        .alloc(pyawa_core::AttributeObject::new(
            module_type,
            core::cell::RefCell::new(Some(state.globals)),
        ))
        .into_raw()
        .cast::<pyawa_core::Header>();
    state.instance.dict_set(modules, "__main__", module);
}

/// 执行类错误的**状态码**：能表达"未接线"的走 `PA_ERR_NOTIMPLEMENTED`
/// （`AB-22`：与"已实现但拒绝"必须区分），脚本异常走 `PA_ERR_RUNTIME`（`AB-21`：异常不跨边界）。
fn exec_error_status(error: &ExecError) -> i32 {
    match error {
        ExecError::NotImplemented { .. }
        | ExecError::Unsupported { .. }
        | ExecError::UnboundLocal { .. } => status::PA_ERR_NOTIMPLEMENTED,
        ExecError::Interrupted => status::PA_ERR_INTERRUPT,
        ExecError::Raised { .. } => status::PA_ERR_RUNTIME,
        ExecError::Decode(_) | ExecError::Frame(_) | ExecError::FellOffEnd => status::PA_ERR_RUNTIME,
        // **不该逃到 ABI 边界**（`PLAN §12.22` S2／A-2a 的内部信号；`execute` 驱动会消费它们）
        // ⇒ 如实当内部错误。
        ExecError::DeferredScriptCall { .. }
        | ExecError::DeferredGeneratorSend { .. }
        | ExecError::DeferredGeneratorIter { .. }
        | ExecError::DeferredGeneratorNext { .. }
        | ExecError::SuspendScriptCall { .. } => status::PA_ERR_RUNTIME,
    }
}

/// 执行类错误的**诊断文本**：如实说"哪一件没接线"，**绝不**假造 Python 消息。
fn exec_error_text(error: &ExecError) -> String {
    match error {
        ExecError::NotImplemented { opcode } => format!("指令 {opcode} 尚未接线"),
        ExecError::Unsupported { opcode, what } => {
            format!("指令 {opcode} 的这个形态尚未接线：{what}")
        }
        ExecError::UnboundLocal { slot } => {
            format!("局部槽 {slot} 未绑定（UnboundLocalError 未接线）")
        }
        ExecError::Decode(error) => format!("码元解码失败：{error:?}"),
        ExecError::Frame(error) => format!("帧操作失败：{error:?}"),
        ExecError::FellOffEnd => "码元跑完却没有 RETURN_VALUE".to_owned(),
        ExecError::Interrupted => "执行被中断".to_owned(),
        ExecError::Raised { .. } => "脚本抛出异常".to_owned(),
        ExecError::DeferredScriptCall { .. } => {
            "内部错误：延迟脚本调用逃逸到 ABI 边界（驱动未消费）".to_owned()
        }
        ExecError::DeferredGeneratorSend { .. } => {
            "内部错误：延迟生成器委托逃逸到 ABI 边界（驱动未消费）".to_owned()
        }
        ExecError::SuspendScriptCall { .. } => {
            "内部错误：挂起子调用逃逸到 ABI 边界（驱动未消费）".to_owned()
        }
        ExecError::DeferredGeneratorIter { .. } => {
            "内部错误：生成器迭代委托逃逸到 ABI 边界（驱动未消费）".to_owned()
        }
        ExecError::DeferredGeneratorNext { .. } => {
            "内部错误：生成器 next 委托逃逸到 ABI 边界（驱动未消费）".to_owned()
        }
    }
}

/// **`AB-61`**：`pa_options`——**尺寸标记**结构（首字段 `size`，惯例同 `AB-43`／`AB-51`）。
///
/// 以后追加字段**不改签名**：运行时按 `min(宿主 size, 自身 size)` 有界读。
#[repr(C)]
pub struct pa_options {
    /// 本结构体的字节数（宿主编译时的值）。
    pub size: usize,
    /// **检查档位**（`TS-31`）：`0` ＝ 浅层（`TS-31` 的默认）、`1` ＝ 深层。
    pub check_tier: u32,
    /// **优化级**（`IM-19`）：`0` ＝ 默认；本层没有优化器 ⇒ 目前不改发射（口径见 `compile`）。
    pub optimization: u32,
}

/// 读宿主的 `pa_options`（`AB-61`；有界读，`AB-43` 的惯例）。
///
/// - `NULL` ⇒ `Some((浅层, 0))`——`AB-61` 明写允许不传，`NULL` 只能是**默认**（浅层 ＋ 默认优化级）
/// - `size` 盖不住这两个字段、`check_tier` 不是 `0`／`1`、优化级超出 `u8` ⇒ `None`
///   （宿主用法错误 ⇒ 调用点返 `PA_ERR_INVALID`；**禁止**静默降级）
///
/// # Safety
///
/// `options` 要么是 `NULL`，要么指向一块至少 `size_of::<usize>()` 字节可读的内存。
unsafe fn read_options(options: *const pa_options) -> Option<(CheckTier, u8)> {
    if options.is_null() {
        return Some((CheckTier::Shallow, 0));
    }
    // SAFETY: 调用方保证至少能读 `size` 字段。
    let declared = unsafe { core::ptr::read_unaligned(core::ptr::addr_of!((*options).size)) };
    let limit = declared.min(core::mem::size_of::<pa_options>());
    let optimization_offset = core::mem::offset_of!(pa_options, optimization);
    if limit < optimization_offset + core::mem::size_of::<u32>() {
        // `check_tier` 在 `optimization` 之前、宽度相同 ⇒ 盖得住后者就盖得住前者
        return None;
    }
    // SAFETY: 两个偏移都落在宿主声明的尺寸内（上面已查 `limit`）。
    let raw_tier = unsafe { core::ptr::read_unaligned(core::ptr::addr_of!((*options).check_tier)) };
    let raw_optimization =
        unsafe { core::ptr::read_unaligned(core::ptr::addr_of!((*options).optimization)) };
    let check_tier = match raw_tier {
        0 => CheckTier::Shallow,
        1 => CheckTier::Deep,
        _ => return None,
    };
    // `IM-19` 的头部字段是 1 字节 ⇒ 超出 `u8` 的值本层收不了（如实报用法错误，不截断）
    let optimization = u8::try_from(raw_optimization).ok()?;
    Some((check_tier, optimization))
}

/// `pa_exec_string(st, src, len, chunkname, mode, options)`：执行一段源码
/// （`§15.3`，栈契约 `—`）。
///
/// `mode` **显式必填、无默认**（`AB-7`）：`"python"`／`"pyawa"`；其余（含空串与 `NULL`）⇒
/// `PA_ERR_INVALID`（`AB-60`）。源码解析失败 ⇒ `PA_ERR_SYNTAX`，宿主据此分辨"传错参数"与
/// "脚本自己有问题"。
///
/// `options`（`AB-61`）**可传 `NULL`**——`NULL` ＝ `TS-31` 的默认档（浅层）＋ 默认优化级；
/// 传了就以宿主给的**检查档位**（深层会按 `BC-25` ②发边界检查）与**优化级**（`IM-19`；
/// 本层没有优化器 ⇒ 目前不改发射）编译。
///
/// 模块顶层在**本实例的全局命名空间**里跑（与 `pa_getglobal`／`pa_setglobal`／`pa_register`
/// 同一份）⇒ 脚本能调到 `pa_register` 注入的宿主函数，结果用 `pa_getglobal` 取回。
/// 执行结果**不进栈**（`§15.3` 的栈契约是 `—`）；失败时错误信息经 `pa_errmsg` 取（`AB-48`）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针；`source`／`chunkname`／`mode` 要么 `NULL`，
/// 要么按各自契约指向可读内存（`len < 0` ⇒ `source` 须 NUL 结尾）；`options` 要么 `NULL`、
/// 要么指向至少 `size_of::<usize>()` 字节可读的 [`pa_options`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_exec_string(
    state: *mut pa_state,
    source: *const c_char,
    length: isize,
    chunkname: *const c_char,
    mode: *const c_char,
    options: *const pa_options,
) -> i32 {
    install_panic_hook();
    let _ = take_panic_text();
    let outcome = boundary(|| {
        let state = state_or!(state);
        state.exec_serial = state.exec_serial.wrapping_add(1);
        // `AB-61`：编译输入经 pa_options 过界（NULL ⇒ 浅层 ＋ 默认优化级）
        // SAFETY: 调用方按 read_options 的契约给出 options。
        let Some((check_tier, optimization)) = (unsafe { read_options(options) }) else {
            state.set_message(
                "pa_options 不合法：size 盖不住字段、check_tier 不是 0／1，或优化级超出 u8（`AB-61`）",
            );
            return status::PA_ERR_INVALID;
        };
        // `AB-60`：mode 显式必填、无默认；只认两个全串，禁止从路径后缀或内容推断
        // SAFETY: 调用方保证 mode 要么是 NULL、要么 NUL 结尾。
        let mode_text = unsafe { host::read_c_string(mode, 4096) };
        let Some(compile_mode) = mode_text.as_deref().and_then(exec_mode) else {
            state.set_message(&format!(
                "mode 不合法：{}（`AB-60`：只认 \"python\" 与 \"pyawa\"，全串、大小写敏感）",
                mode_text.as_deref().unwrap_or("NULL")
            ));
            return status::PA_ERR_INVALID;
        };
        // SAFETY: 调用方按 read_source 的契约给出 source／length。
        let Some(source_text) = (unsafe { read_source(source, length) }) else {
            state.set_message("源代码不合法：NULL 配正长度，或不是合法 UTF-8（宿主用法错误）");
            return status::PA_ERR_INVALID;
        };
        // `chunkname` 当前还不进产物（`compile` 的注）；空／缺省时取一个可辨识的名字
        // SAFETY: 调用方保证 chunkname 要么是 NULL、要么 NUL 结尾。
        let chunk = unsafe { host::read_c_string(chunkname, 4096) }
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "<string>".to_owned());
        let host_signatures = compiled_host_signatures(state);
        let unit = match compile_with_host_functions(
            &source_text,
            &chunk,
            compile_mode,
            check_tier,
            optimization,
            &host_signatures,
        ) {
            Ok(unit) => unit,
            Err(CompileError::Syntax(message)) => {
                state.set_message(&message);
                return status::PA_ERR_SYNTAX;
            }
            Err(CompileError::Unsupported(message)) => {
                state.set_message(&message);
                return status::PA_ERR_NOTIMPLEMENTED;
            }
            // `AB-20`：`PA_ERR_SYNTAX` 的语义就是"**编译期**错误"（不是"语法"二字面）；
            // `TS-47` 的静态类型错属于同一档：宿主拿消息、脚本没起来。
            Err(CompileError::TypeAssignment(message)) => {
                state.set_message(&message);
                return status::PA_ERR_SYNTAX;
            }
            // 编译期栈预算超限（深嵌套源码）：同样属 `AB-20` 的"编译期错误"档；消息是参照的
            // `Parser stack overflowed - Python source too complex to parse` 文案。
            Err(CompileError::Memory(message)) => {
                state.set_message(&message);
                return status::PA_ERR_SYNTAX;
            }
        };
        let Some(frame_type) = state.instance.type_named("frame") else {
            state.set_message("引导期没有登记 frame 类型（内部缺陷）");
            return status::PA_ERR_RUNTIME;
        };
        // 脚本语义：跑之前把 `__name__` 补上（宿主绑过就不动它）
        ensure_module_name(state);
        // **`sys.modules["__main__"]`** ✓（task-20 第 2 轮）
        install_main_module(state);
        // `co_filename`：显式设置过（CLI）就用它；否则**参照口径**＝`compile(source, filename, …)`
        // 里的 `filename` 参数（本 ABI 的 `chunkname` ✓）⇒ `<string>` 一族 ✓。
        let code = match state.program_filename.as_deref() {
            Some(filename) => pyawa_core::compile::instantiate_named(&state.instance, &unit, filename),
            None => pyawa_core::compile::instantiate_named(&state.instance, &unit, &chunk),
        };
        let namespace = state.globals;
        // 帧接手**一份新引用**（`Frame::for_code_with_namespace` 的口径）
        // SAFETY: namespace 由本状态持有，存活。
        unsafe { state.instance.incref_object(namespace.as_ptr()) };
        let frame = state
            .instance
            .alloc(Frame::for_code_with_namespace(frame_type, &code, namespace));
        // 先把（状态码, 诊断文本）定成不借本状态的值，再收掉帧与 code 的借用
        let (code_status, message) = match pyawa_core::execute(&state.instance, &frame) {
            Ok(_) => (status::PA_OK, None),
            Err(ExecError::Raised { exception }) => {
                let message = Some(exception_message(&state.instance, exception.get()));
                // **归还异常引用**（round 81）：见 `pyawa_core::RaiseRef::discard`（RAII，阶段 2/A）✓。
                // **`SystemExit` 不能丢** ✗：宿主之后按它决定进程退出码／stderr 文本
                //（`uncaught_system_exit` 读 `pending_exception` ✓）。
                // SAFETY: exception 是存活对象；类型查表都在本实例内 ✓。
                let raised_type = unsafe { exception.get().as_ref() }.ty();
                let is_system_exit = state
                    .instance
                    .type_named("SystemExit")
                    .is_some_and(|base| state.instance.is_subtype(raised_type, base));
                if is_system_exit {
                    // **保留 `pending` 槽**（CLI 还要读它决定退出码），只归还 `Err` 那份。
                    exception.release_keeping_pending();
                } else {
                    // RAII：还 `Err` 那份；`pending` 槽若仍是它则清槽（同旧 `discard_raised`）。
                    exception.discard();
                }
                (status::PA_ERR_RUNTIME, message)
            }
            Err(ExecError::Interrupted) => (status::PA_ERR_INTERRUPT, None),
            Err(error) => (exec_error_status(&error), Some(exec_error_text(&error))),
        };
        drop(frame);
        drop(code);
        // 成功也清掉旧信息：`AB-48` 的借用禁止在后续调用之后继续用，留着会看错
        state.message = message.and_then(|text| CString::new(text.replace('\0', " ")).ok());
        code_status
    });
    // **"状态非 OK 却没有任何消息"这一格，用 panic 文本回填**（第 327 轮）：`boundary` 把 panic
    // 折成 `PA_ERR_RUNTIME` 时不会给消息 ✗ ⇒ 宿主只看到"状态 1、空消息" ✓。这里**按次**回填 ✓
    // （进函数时已清槽 ✓），于是"内部缺陷"至少能带上一句**具体是哪一处 panic** ✓。
    // **只要这一趟记到了 panic，就把它（含位置）附到消息上**（第 329 轮）：先前只在"消息为空"时
    // 回填 ✗ ⇒ 那些**已经带了别的文本**的失败看不到 panic 位置 ✗（实测 `RefCell already mutably
    // borrowed` 就属于这种 ✓）。附在**原消息之后**，不改动原有语义 ✓。
    if let Some(text) = take_panic_text() {
        let text = text.replace('\0', " ");
        if let Some(state) = unsafe { state.as_mut() } {
            let merged = match &state.message {
                Some(existing) => format!(
                    "{}（内部 panic：{}）",
                    existing.to_string_lossy(),
                    text
                ),
                None => format!("内部 panic：{}", text),
            };
            state.message = CString::new(merged).ok();
        }
    }
    outcome
}

/// **`§15.3`** `pa_exec_file(st, path, mode, opts)`：执行文件（源经 **`fs` 域**读入，`IM-15`）。
///
/// - 宿主注册了 `fs` 域（或使用电池版 `paL_newstate`）⇒ 读文件 → 复用 `pa_exec_string` 的
///   编译/执行路径（`mode`/`opts` 语义同 `AB-60`/`AB-61`）；
/// - **没有能力提供者**（最小 ABI 产物，宿主 `capabilities=NULL`）⇒ 如实 `PA_ERR_NOTIMPLEMENTED`
///   （`AB-22`：这是"该嵌入没提供"而不是文件错误）；
/// - 机器错误（ENOENT 等）⇒ `PA_ERR_RUNTIME` 并把 `errno` 写进 `pa_errmsg`（`AB-48`）。
///
/// # Safety
///
/// `state`／`path`／`mode` 按 `AB-57`／`AB-60` 契约；`options` 按 `AB-61`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_exec_file(
    state: *mut pa_state,
    path: *const c_char,
    mode: *const c_char,
    options: *const pa_options,
) -> i32 {
    install_panic_hook();
    let _ = take_panic_text();
    boundary(|| {
        let state = state_or!(state);
        let Some(path_text) = (unsafe { host::read_c_string(path, 4096) }) else {
            state.set_message("pa_exec_file：path 不是合法 C 字符串");
            return status::PA_ERR_INVALID;
        };
        let source = match read_source_via_fs(state, path_text.as_bytes()) {
            Ok(source) => source,
            Err(code) => return code,
        };
        // 复用唯一的编译／执行入口（`mode`/`opts` 的校验也由它负责，不在本函数复制第二份）。
        // SAFETY: state/path/mode/options 都是本函数按契约收到的指针；source 在调用期间存活。
        unsafe {
            pa_exec_string(
                state as *mut pa_state,
                source.as_ptr().cast(),
                source.len() as isize,
                path,
                mode,
                options,
            )
        }
    })
}

/// 经 `fs` 域读整个文件（`pa_exec_file` 用）；错误已写 `pa_errmsg`，直接返回状态码。
fn read_source_via_fs(state: &mut pa_state, path: &[u8]) -> Result<String, i32> {
    let instance = &state.instance;
    let handle = match instance.fs_open(path, 0, 0) {
        Ok(handle) => handle,
        Err(pyawa_core::CapabilityCallError::NotRegistered)
        | Err(pyawa_core::CapabilityCallError::NotImplemented) => {
            state.set_message(
                "pa_exec_file 未提供：该宿主没有注册 `fs` 域（最小 ABI 产物无能力提供者；电池版 `paL_newstate` 有）",
            );
            return Err(status::PA_ERR_NOTIMPLEMENTED);
        }
        Err(pyawa_core::CapabilityCallError::Machine(errno)) => {
            state.set_message(&format!("pa_exec_file：打开文件失败（errno {errno}）"));
            return Err(status::PA_ERR_RUNTIME);
        }
    };
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        match instance.fs_read(handle, &mut buffer) {
            Ok(0) => break,
            Ok(count) => bytes.extend_from_slice(&buffer[..count]),
            Err(pyawa_core::CapabilityCallError::Machine(errno)) => {
                let _ = instance.fs_close(handle);
                state.set_message(&format!("pa_exec_file：读取失败（errno {errno}）"));
                return Err(status::PA_ERR_RUNTIME);
            }
            Err(_) => {
                let _ = instance.fs_close(handle);
                state.set_message("pa_exec_file：`fs` 域未提供读取能力");
                return Err(status::PA_ERR_NOTIMPLEMENTED);
            }
        }
    }
    let _ = instance.fs_close(handle);
    String::from_utf8(bytes).map_err(|_| {
        state.set_message("pa_exec_file：文件不是合法 UTF-8（宿主用法错误）");
        status::PA_ERR_INVALID
    })
}


/// **CX-11-EXEMPT 白名单**：无 panic 面——只读 `len` 字节并拷进 `String`（长度上限由宿主给的 `len` 决定；
/// 不分配实例对象、不执行脚本；非法指针／非 UTF-8 一律回 `PA_ERR_INVALID` ✓）。
///
/// `pa_set_program_filename(st, name, len)`（round 176）：**设置 `co_filename` 的来源**
/// （CLI 在 `pa_exec_bytecode`／`pa_exec_string` 前调；不设 ⇒ 测试占位名 `<pyawa-test>` ✓）。
///
/// # Safety
///
/// `st` 必须是 `pa_create` 交回的存活状态；`name` 必须指向 `len` 个可读字节（NUL 不要求）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_set_program_filename(
    st: *mut pa_state,
    name: *const core::ffi::c_char,
    len: isize,
) -> i32 {
    let Some(state) = (unsafe { st.as_mut() }) else {
        return status::PA_ERR_INVALID;
    };
    if name.is_null() || len < 0 {
        return status::PA_ERR_INVALID;
    }
    let bytes = unsafe { core::slice::from_raw_parts(name.cast::<u8>(), len as usize) };
    match String::from_utf8(bytes.to_vec()) {
        Ok(text) => {
            state.program_filename = Some(text);
            status::PA_OK
        }
        Err(_) => status::PA_ERR_INVALID,
    }
}

/// `pa_set_memory_limit(st, limit)`：**每实例内存配额**（`AB-65`；`limit == 0` ⇒ 取消限制）。
///
/// 语义：活着的分配字节数（`OM-3` 的 `bytes_allocated`）超过 `limit` 时，分配器记一次命中，
/// 运行时在**下一条指令边界**抛**可捕获的** `MemoryError`（不 abort ✗）。宿主可在任意时刻调用
/// （改小到低于当前用量 ⇒ 下一次指令边界即抛 ✓）。配额区间按**活字节**算：对象释放后会回落，
/// 处理块／`finally` 仍可继续执行 ✓。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_set_memory_limit(state: *mut pa_state, limit: u64) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        state.instance.set_memory_limit(limit as usize);
        status::PA_OK
    })
}

/// `pa_memory_used(st, out)`：读取**当前**占用字节数（`OM-3` 的 `bytes_allocated`；`AB-66`）。
///
/// 宿主用它做指标／看门狗；`out` 必须可写（`NULL` ⇒ `PA_ERR_INVALID`）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针；`out` 要么 `NULL`、要么指向可写 `u64`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_memory_used(state: *mut pa_state, out: *mut u64) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if out.is_null() {
            return status::PA_ERR_INVALID;
        }
        // SAFETY: 调用方保证 out 可写。
        unsafe { *out = state.instance.bytes_allocated() as u64 };
        status::PA_OK
    })
}

/// `pa_exec_bytecode(st, buf, len)`：执行 `.pyac`——**产物容器与装载器尚未接线**（`P3-12`）⇒
/// **`.pyac` 装载器**（第 404 轮接线 ✓）：解码产物头部与代码段 ⇒ 执行（`IM-18`…`IM-21`、`BC-29`）。
///
/// `AB-60` 明写本条**没有 `mode` 参数**——模式／优化级／检查档位**三样都在产物头部** ✓
/// （`IM-19`），本函数**不**接受 `pa_options` ✓；头部那三项在**编译期**已经化进代码段 ✓。
///
/// **参数校验**（`AB-22`：已实现 ⇒ 与"未提供"必须区分 ✓）：
/// `buffer == NULL` 或 `length <= 0` ⇒ `PA_ERR_INVALID`；头部／代码段坏 ⇒ `PA_ERR_INVALID`；
/// **指令集版本不符 ⇒ `PA_ERR_INVALID`**（`BC-29`：判陈旧、不加载 ✓）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针；`buffer` 要么 `NULL`、要么指向 `length`
/// 字节可读。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_exec_bytecode(
    state: *mut pa_state,
    buffer: *const c_void,
    length: isize,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        state.exec_serial = state.exec_serial.wrapping_add(1);
        if buffer.is_null() || length <= 0 {
            state.set_message("字节码不合法：NULL 配非正长度（宿主用法错误）");
            return status::PA_ERR_INVALID;
        }
        // SAFETY: 调用方保证 buffer 指向 length 字节可读（本函数只读，不接管所有权）。
        let bytes = unsafe { core::slice::from_raw_parts(buffer.cast::<u8>(), length as usize) };
        let product = match pyawa_core::pyac::decode(
            bytes,
            pyawa_core::opcode_metadata::INSTRUCTION_SET_VERSION,
        ) {
            Ok(product) => product,
            Err(pyawa_core::pyac::PyacError::VersionMismatch { found, expected }) => {
                let message = format!("产物指令集版本 {found} 与运行时 {expected} 不符，判为陈旧（BC-29）");
                state.set_message(&message);
                return status::PA_ERR_INVALID;
            }
            Err(error) => {
                let message = format!("`.pyac` 产物读不出来：{error:?}");
                state.set_message(&message);
                return status::PA_ERR_INVALID;
            }
        };
        let unit = match pyawa_core::pyac::decode_unit(&product.code) {
            Ok(unit) => unit,
            Err(error) => {
                let message = format!("`.pyac` 代码段读不出来：{error:?}");
                state.set_message(&message);
                return status::PA_ERR_INVALID;
            }
        };
        let Some(frame_type) = state.instance.type_named("frame") else {
            state.set_message("引导期没有登记 frame 类型（内部缺陷）");
            return status::PA_ERR_RUNTIME;
        };
        ensure_module_name(state);
        // **`sys.modules["__main__"]`** ✓（task-20 第 2 轮）：CLI 走的是**这一条**（产物路径 ✓）。
        install_main_module(state);
        // **`co_filename` 的来源**（round 176）：CLI 在 `pa_exec_bytecode` 前用
        // `pa_set_program_filename` 给出**脚本路径** ✓（参照的 `f_code.co_filename` 就是它 ✓）。
        if std::env::var_os("PYAWA_FILENAME_DEBUG").is_some() {
            eprintln!("[filename] bytecode path program_filename={:?}", state.program_filename);
        }
        let code = match state.program_filename.as_deref() {
            Some(filename) => pyawa_core::compile::instantiate_named(&state.instance, &unit, filename),
            None => instantiate(&state.instance, &unit),
        };
        let namespace = state.globals;
        // 帧接手**一份新引用**（`Frame::for_code_with_namespace` 的口径）
        // SAFETY: namespace 由本状态持有，存活。
        unsafe { state.instance.incref_object(namespace.as_ptr()) };
        let frame = state
            .instance
            .alloc(Frame::for_code_with_namespace(frame_type, &code, namespace));
        let (code_status, message) = match pyawa_core::execute(&state.instance, &frame) {
            Ok(_) => (status::PA_OK, None),
            Err(ExecError::Raised { exception }) => {
                let message = Some(exception_message(&state.instance, exception.get()));
                // **归还异常引用**（round 81）：见 `pyawa_core::RaiseRef::discard`（RAII，阶段 2/A）✓。
                // **`SystemExit` 不能丢** ✗：宿主之后按它决定进程退出码／stderr 文本
                //（`uncaught_system_exit` 读 `pending_exception` ✓）。
                // SAFETY: exception 是存活对象；类型查表都在本实例内 ✓。
                let raised_type = unsafe { exception.get().as_ref() }.ty();
                let is_system_exit = state
                    .instance
                    .type_named("SystemExit")
                    .is_some_and(|base| state.instance.is_subtype(raised_type, base));
                if is_system_exit {
                    // **保留 `pending` 槽**（CLI 还要读它决定退出码），只归还 `Err` 那份。
                    exception.release_keeping_pending();
                } else {
                    // RAII：还 `Err` 那份；`pending` 槽若仍是它则清槽（同旧 `discard_raised`）。
                    exception.discard();
                }
                (status::PA_ERR_RUNTIME, message)
            }
            Err(ExecError::Interrupted) => (status::PA_ERR_INTERRUPT, None),
            Err(error) => (exec_error_status(&error), Some(exec_error_text(&error))),
        };
        drop(frame);
        drop(code);
        state.message = message.and_then(|text| CString::new(text.replace('\0', " ")).ok());
        code_status
    })
}

/// `pa_errmsg(pa_state *state)`：取错误信息（**借用**；`AB-48`：宿主禁止在后续 API 调用之后
/// 继续使用它）。没有错误信息时返回 `NULL`。
///
/// 本入口返回**指针**而不是状态码 ⇒ 走 [`boundary_ptr`]（panic 被捕获时给 `NULL`，
/// 说明写进实例消息；`AB-3`／`CX-11`）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_errmsg(state: *mut pa_state) -> *const c_char {
    // 闭包**写在 `unsafe` 块外**：里面的 `unsafe` 块各自明确（不靠外层继承）。
    let read_message = || {
        let Some(state) = (unsafe { state.as_ref() }) else {
            return core::ptr::null();
        };
        match &state.message {
            Some(message) => message.as_ptr(),
            None => core::ptr::null(),
        }
    };
    // SAFETY: 调用方保证 state 是 pa_create 交回且尚未销毁的指针；boundary_ptr 只用它回填消息。
    unsafe { boundary_ptr(state, read_message) }
}

// ---- 版本三件套（§15.3 里唯一不依赖 `pa_create` 的三条）----

/// 版本字符串（静态、NUL 结尾，`§15` 的 `pa_version`）。
const VERSION_C: &[u8] = b"0.0.0\0";

/// `pa_version()`：Pyawa 版本字符串（静态）。
///
/// **CX-11-EXEMPT 白名单**：无 panic 面——返回静态常量的指针，不分配、不碰实例、不执行脚本。
///
/// # Safety
///
/// 返回的指针指向**静态**内存，进程存活期内一直有效；返回类型是 `*const c_char`。
#[unsafe(no_mangle)]
pub extern "C" fn pa_version() -> *const c_char {
    VERSION_C.as_ptr().cast::<c_char>()
}

/// `pa_abi_version()`：ABI 版本号（`AB-45` 的 `PA_ABI_VERSION`）。
///
/// **CX-11-EXEMPT 白名单**：无 panic 面——返回编译期常量的值，无函数体逻辑。
#[unsafe(no_mangle)]
pub extern "C" fn pa_abi_version() -> u32 {
    PA_ABI_VERSION
}

/// `pa_abi_size()`：函数表字节数（`AB-45` 的 `PA_ABI_SIZE`）。
///
/// **CX-11-EXEMPT 白名单**：无 panic 面——返回编译期常量的值，无函数体逻辑。
#[unsafe(no_mangle)]
pub extern "C" fn pa_abi_size() -> usize {
    PA_ABI_SIZE
}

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

/// `pa_gettop(st)`：当前栈深。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_gettop(state: *mut pa_state) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        state.stack.len() as i32
    })
}

/// `pa_settop(st, n)`：设置栈深（±；越界 `PA_ERR_INVALID`，`AB-12`）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_settop(state: *mut pa_state, count: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if count < 0 {
            return status::PA_ERR_INVALID;
        }
        let count = count as usize;
        if count < state.stack.len() {
            for slot in state.stack.truncate(count) {
                if slot.owned {
                    // SAFETY: 该引用由栈持有。
                    unsafe { state.instance.release_object(slot.object.as_ptr()) };
                }
            }
            return status::PA_OK;
        }
        let nil = state.instance.singletons().none();
        state.stack.grow_to(count, nil)
    })
}

/// `pa_pushvalue(st, idx)`：压入栈上某项的副本（持有一个引用，`AB-10`）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushvalue(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(slot) = state.stack.get(index) else {
            return status::PA_ERR_INVALID;
        };
        // SAFETY: 该槽位持有／借用一份存活引用。
        unsafe { state.instance.incref_object(slot.object.as_ptr()) };
        state.stack.push_owned(slot.object)
    })
}

/// `pa_pop(st, n)`：弹出并释放（`AB-10`／`OM-20`）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pop(state: *mut pa_state, count: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if count < 0 || count as usize > state.stack.len() {
            return status::PA_ERR_INVALID;
        }
        for _ in 0..count {
            if let Some(slot) = state.stack.pop_slot() {
                if slot.owned {
                    // SAFETY: 该引用由栈持有。
                    unsafe { state.instance.release_object(slot.object.as_ptr()) };
                }
            }
        }
        status::PA_OK
    })
}

/// `pa_type(st, idx)`：类型标签（取值见 [`stack::tag`]）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        match state.stack.get(index) {
            Some(slot) => tag_of(&state.instance, slot.object),
            None => status::PA_ERR_INVALID,
        }
    })
}

/// **`AB-76`**：真实类型身份（`pa_type` 仍只给 `AB-63` 的值类别）。
///
/// 对任意值返回其**真实类型对象**的不透明句柄（借用，`AB-15`；实例存活期内有效）：
/// 宿主对象 → 其注册类型、模块 → 模块类型、普通实例 → 其类、内建值 → 对应内建类型。
/// 越界／`typeid_out == NULL` ⇒ `PA_ERR_INVALID`。类型身份**不**用 `PA_THANDLE` 猜。
///
/// # Safety
///
/// `typeid_out` 必须可写；`state` 按 `AB-57`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_typeid(
    state: *mut pa_state,
    index: i32,
    typeid_out: *mut *mut c_void,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if typeid_out.is_null() {
            state.set_message("`AB-76`：`typeid_out` 为 NULL");
            return status::PA_ERR_INVALID;
        }
        let Some(slot) = state.stack.get(index) else {
            state.set_message("`AB-76`：栈索引越界");
            return status::PA_ERR_INVALID;
        };
        let ty = state.instance.type_of(slot.object);
        // 类型对象由注册表持有、实例存活期内有效 ⇒ 借用句柄可直接交回（AB-14／AB-15）。
        // SAFETY: 调用方保证 typeid_out 可写。
        unsafe { *typeid_out = ty.cast::<Header>().as_ptr().cast() };
        status::PA_OK
    })
}

/// 判定类函数（`pa_is*`）共用：命中给 1，否则 0；索引非法给 `PA_ERR_INVALID`。
///
/// **不含** `catch_unwind`——边界由下面 7 个导出入口各自显式加（`AB-3`／`CX-11`；
/// 于是机械化守卫在**每个入口的函数体**里都看得到 `boundary(`，不必靠"谁调了谁"的记忆）。
unsafe fn is_tag_inner(state: *mut pa_state, index: i32, wanted: i32) -> i32 {
    let state = state_or!(state);
    match state.stack.get(index) {
        Some(slot) => i32::from(tag_of(&state.instance, slot.object) == wanted),
        None => status::PA_ERR_INVALID,
    }
}

/// `pa_isnil(st, idx)`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_isnil(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { is_tag_inner(state, index, tag::PA_TNIL) })
}

/// `pa_isboolean(st, idx)`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_isboolean(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { is_tag_inner(state, index, tag::PA_TBOOLEAN) })
}

/// `pa_isinteger(st, idx)`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_isinteger(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { is_tag_inner(state, index, tag::PA_TINTEGER) })
}

/// `pa_isnumber(st, idx)`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_isnumber(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { is_tag_inner(state, index, tag::PA_TNUMBER) })
}

/// `pa_isstring(st, idx)`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_isstring(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { is_tag_inner(state, index, tag::PA_TSTRING) })
}

/// `pa_istable(st, idx)`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_istable(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { is_tag_inner(state, index, tag::PA_TTABLE) })
}

/// `pa_isfunction(st, idx)`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_isfunction(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { is_tag_inner(state, index, tag::PA_TFUNCTION) })
}

/// `pa_pushnil(st)`：压入 `None`（+1）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushnil(state: *mut pa_state) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let nil = state.instance.singletons().none();
        // SAFETY: 单例由实例持有；栈要自己那份。
        unsafe { state.instance.incref_object(nil.as_ptr()) };
        state.stack.push_owned(nil)
    })
}

/// `pa_pushboolean(st, b)`：压入布尔（+1）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushboolean(state: *mut pa_state, value: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let flag = state.instance.singletons().boolean(value != 0);
        // SAFETY: 单例由实例持有。
        unsafe { state.instance.incref_object(flag.as_ptr()) };
        state.stack.push_owned(flag)
    })
}

/// `pa_pushinteger(st, i)`：压入整数（+1）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushinteger(state: *mut pa_state, value: i64) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let object = state.instance.new_int(value);
        state.stack.push_owned(object)
    })
}

/// `pa_pushnumber(st, d)`：压入浮点（+1）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushnumber(state: *mut pa_state, value: f64) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let float_type = match state.instance.type_named("float") {
            Some(ty) => ty,
            None => return status::PA_ERR_RUNTIME,
        };
        let object = state
            .instance
            .alloc(FloatObject::new(float_type, value))
            .into_raw()
            .cast::<Header>();
        state.stack.push_owned(object)
    })
}

/// `pa_pushstring(st, s, len)`：压入字符串（**复制**语义；`len < 0` 时按 NUL 结尾算）。
///
/// # Safety
///
/// `s` 要么是 `NULL`（且 `len <= 0`），要么指向 `len` 字节可读（`len < 0` 时须 NUL 结尾）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushstring(
    state: *mut pa_state,
    text: *const c_char,
    len: isize,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let bytes: &[u8] = if text.is_null() {
            if len > 0 {
                return status::PA_ERR_INVALID;
            }
            &[]
        } else if len < 0 {
            // SAFETY: 调用方保证 NUL 结尾。
            unsafe { core::ffi::CStr::from_ptr(text) }.to_bytes()
        } else {
            // SAFETY: 调用方保证 len 字节可读。
            unsafe { core::slice::from_raw_parts(text.cast::<u8>(), len as usize) }
        };
        let owned = match String::from_utf8(bytes.to_vec()) {
            Ok(text) => text,
            Err(_) => return status::PA_ERR_INVALID,
        };
        let object = state.instance.new_str(&owned);
        state.stack.push_owned(object)
    })
}

/// `pa_pushbytes(st, p, len)`：压入字节串（**复制**语义；`len < 0` 时按 NUL 结尾算）。
///
/// `AB-62`：`bytes` 走**这一条**（不新增函数）——二进制不能无损穿过十进制文本。
///
/// # Safety
///
/// 同 [`pa_pushstring`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushbytes(state: *mut pa_state, bytes: *const c_char, len: isize) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let slice: &[u8] = if bytes.is_null() {
            if len > 0 {
                return status::PA_ERR_INVALID;
            }
            &[]
        } else if len < 0 {
            // SAFETY: 调用方保证 NUL 结尾。
            unsafe { core::ffi::CStr::from_ptr(bytes) }.to_bytes()
        } else {
            // SAFETY: 调用方保证 len 字节可读。
            unsafe { core::slice::from_raw_parts(bytes.cast::<u8>(), len as usize) }
        };
        let object = state.instance.new_bytes(slice);
        state.stack.push_owned(object)
    })
}

/// `pa_pushintstring(st, s, len)`：从**十进制**串构造整数并压栈（`+1`）——`AB-62`。
///
/// - 语义**就是**参照的 `int(s)`：这里**不自己解析**，而是把串交给 `int` 类型的构造槽
///   （**一处真相**：接受哪些写法、位数上限、消息都跟着那条路走）
/// - `len < 0` ⇒ 按 NUL 结尾算（与 [`pa_pushstring`] 同口径）
/// - 失败：**解析失败 ⇒ `PA_ERR_INVALID`**；**位数超上限 ⇒ `PA_ERR_RUNTIME`**（照 `AB-62`
///   的"超限 ⇒ `ValueError`"——本 ABI 里脚本异常走 `PA_ERR_RUNTIME`，消息经 `pa_errmsg` 取）
///
/// # Safety
///
/// `s` 要么是 `NULL`（且 `len <= 0`），要么指向 `len` 字节可读（`len < 0` 时须 NUL 结尾）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushintstring(
    state: *mut pa_state,
    text: *const c_char,
    len: isize,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let slice: &[u8] = if text.is_null() {
            if len > 0 {
                return status::PA_ERR_INVALID;
            }
            &[]
        } else if len < 0 {
            // SAFETY: 调用方保证 NUL 结尾。
            unsafe { core::ffi::CStr::from_ptr(text) }.to_bytes()
        } else {
            // SAFETY: 调用方保证 len 字节可读。
            unsafe { core::slice::from_raw_parts(text.cast::<u8>(), len as usize) }
        };
        let Ok(owned) = String::from_utf8(slice.to_vec()) else {
            // 非 UTF-8 不可能是 `int()` 收的十进制串
            return status::PA_ERR_INVALID;
        };
        // 位数上限的**分类**（不在这里拦——拦与消息都在 `int()` 那条路上）：
        // 超限属于 `AB-62` 的"⇒ ValueError"，其余解析失败属于 `PA_ERR_INVALID`
        let limit = state.instance.int_max_str_digits();
        let digits = owned
            .chars()
            .filter(|character| character.is_ascii_digit())
            .count();
        let over_limit = limit != 0 && digits > limit as usize;

        let Some(int_type) = state.instance.type_named("int") else {
            return status::PA_ERR_RUNTIME;
        };
        let callable = state.instance.type_value(int_type);
        let argument = state.instance.new_str(&owned);
        let outcome = pyawa_core::call_value(&state.instance, callable, &[argument], &[]);
        match outcome {
            Ok(value) => state.stack.push_owned(value),
            Err(pyawa_core::ExecError::Raised { exception }) => {
                let message = exception_message(&state.instance, exception.get());
                state.set_message(&message);
                if over_limit {
                    status::PA_ERR_RUNTIME
                } else {
                    status::PA_ERR_INVALID
                }
            }
            Err(other) => {
                state.set_message(&exec_error_text(&other));
                exec_error_status(&other)
            }
        }
    })
}


/// `pa_pushhandle(st, h)`：压入已有对象句柄（不透明，`AB-14`）——**新增一份引用**。
///
/// # Safety
///
/// `handle` 必须是本实例此前通过 ABI 取得的、仍然有效的句柄。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushhandle(state: *mut pa_state, handle: *mut c_void) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(object) = NonNull::new(handle.cast::<Header>()) else {
            return status::PA_ERR_INVALID;
        };
        // SAFETY: 调用方保证句柄有效。
        unsafe { state.instance.incref_object(object.as_ptr()) };
        state.stack.push_owned(object)
    })
}

/// `pa_toboolean(st, idx)`：真值转换（给 0／1）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_toboolean(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        match state.stack.get(index) {
            Some(slot) => i32::from(truthy(&state.instance, slot.object)),
            None => status::PA_ERR_INVALID,
        }
    })
}

/// `pa_tointeger(st, idx)`：整数转换；失败 `PA_ERR_INVALID`。
///
/// **超出 `i64` 的整数**本接口**表达不了** ⇒ 如实返 `PA_ERR_NOTIMPLEMENTED`（`AB-22`："未提供"
/// 与"用法错"分得开）。**任意精度走 `pa_tointstring`／`pa_pushintstring`（`AB-62`）**——§12.18 C6
/// 复核结论：大整数 ABI 面**无新通道缺口**，本函数只承担 i64 投影；别在这里截断。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_tointeger(state: *mut pa_state, index: i32, out: *mut i64) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if out.is_null() {
            return status::PA_ERR_INVALID;
        }
        let Some(slot) = state.stack.get(index) else {
            return status::PA_ERR_INVALID;
        };
        let value = match tag_of(&state.instance, slot.object) {
            tag::PA_TINTEGER => {
                // SAFETY: 类型身份已确认。
                let payload = unsafe { &*slot.object.as_ptr().cast::<IntObject>() }.value.clone();
                match payload.to_i64() {
                    Some(value) => value,
                    None => {
                        state.set_message(
                            "这个整数超出 i64：任意精度用 `pa_tointstring`（`AB-62`）；本函数只给 i64 投影（§12.18 C6）",
                        );
                        return status::PA_ERR_NOTIMPLEMENTED;
                    }
                }
            }
            tag::PA_TBOOLEAN => {
                // SAFETY: 同上。
                i64::from(unsafe { &*slot.object.as_ptr().cast::<pyawa_core::BoolObject>() }.value)
            }
            tag::PA_TNUMBER => {
                // SAFETY: 同上。
                unsafe { &*slot.object.as_ptr().cast::<FloatObject>() }.value as i64
            }
            _ => return status::PA_ERR_INVALID,
        };
        // SAFETY: 调用方保证 out 可写。
        unsafe { *out = value };
        status::PA_OK
    })
}

/// `pa_tonumber(st, idx)`：浮点转换；失败 `PA_ERR_INVALID`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_tonumber(state: *mut pa_state, index: i32, out: *mut f64) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if out.is_null() {
            return status::PA_ERR_INVALID;
        }
        let Some(slot) = state.stack.get(index) else {
            return status::PA_ERR_INVALID;
        };
        let value = match tag_of(&state.instance, slot.object) {
            tag::PA_TNUMBER => {
                // SAFETY: 类型身份已确认。
                unsafe { &*slot.object.as_ptr().cast::<FloatObject>() }.value
            }
            tag::PA_TINTEGER => {
                // SAFETY: 同上。大整数走 `to_f64`（正确舍入；溢出给 ±inf）
                unsafe { &*slot.object.as_ptr().cast::<IntObject>() }.value.to_bigint().to_f64()
            }
            _ => return status::PA_ERR_INVALID,
        };
        // SAFETY: 调用方保证 out 可写。
        unsafe { *out = value };
        status::PA_OK
    })
}

/// `pa_tostring(st, idx, len*)`：取只读视图（**借用**，`AB-15`／`AB-48`）。
///
/// 返回的指针在**下一次可能改写它的调用**之前有效（本实现把它放在状态的 `view` 里）。
/// 返回指针 ⇒ 走 [`boundary_ptr`]（panic 被捕获时给 `NULL`，`CX-11`）。
///
/// # Safety
///
/// `len` 可为 `NULL`；否则须可写。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_tostring(
    state: *mut pa_state,
    index: i32,
    len: *mut usize,
) -> *const c_char {
    // 闭包**写在 `unsafe` 块外**：里面的 `unsafe` 块各自明确（不靠外层继承）。
    let read_view = || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null();
        };
        if state.diagnostic {
            return core::ptr::null();
        }
        let Some(slot) = state.stack.get(index) else {
            return core::ptr::null();
        };
        if tag_of(&state.instance, slot.object) != tag::PA_TSTRING {
            return core::ptr::null();
        }
        // SAFETY: 类型身份已确认。
        let text = unsafe { &*slot.object.as_ptr().cast::<StrObject>() }
            .value()
            .to_owned();
        if !len.is_null() {
            // SAFETY: 调用方保证 len 可写。
            unsafe { *len = text.len() };
        }
        state.view = Some(text.into_bytes());
        match &state.view {
            Some(bytes) => bytes.as_ptr().cast::<c_char>(),
            None => core::ptr::null(),
        }
    };
    // SAFETY: 调用方保证 state 是 pa_create 交回且尚未销毁的指针；boundary_ptr 只用它回填消息。
    unsafe { boundary_ptr(state, read_view) }
}

/// `pa_tointstring(st, idx, len*)`：**整数**的十进制只读**借用**视图（`AB-62`；约定同
/// [`pa_tostring`]：指针在下一次可能改写它的调用之前有效，`AB-48`）。
///
/// **覆盖全部整数**（`i64` 内的也走它 ⇒ 宿主只需一条统一路径）。失败返 `NULL`：
/// **非整数**（`bool` 也算——它的 `i64` 视图走 `pa_tointeger`）与**位数超上限**（`TS-45` 的
/// `sys.get_int_max_str_digits()`）；原因写进实例消息，`pa_errmsg` 取。
///
/// 渲染走 `OM-11` 的 `str` 槽（**一处真相**：位数上限与消息都跟着 [`Instance::object_str`]）。
/// 返回指针 ⇒ 走 [`boundary_ptr`]（panic 被捕获时给 `NULL`，`CX-11`）。
///
/// # Safety
///
/// `len` 可为 `NULL`；否则须可写。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_tointstring(
    state: *mut pa_state,
    index: i32,
    len: *mut usize,
) -> *const c_char {
    // 闭包**写在 `unsafe` 块外**：里面的 `unsafe` 块各自明确（不靠外层继承）。
    let read_view = || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null();
        };
        if state.diagnostic {
            return core::ptr::null();
        }
        let Some(slot) = state.stack.get(index) else {
            return core::ptr::null();
        };
        // `bool` 是 `int` 的子类型（`TS-40`），但"整数的十进制"不含它 ⇒ 明确拒掉，
        // 不把 `True` 静默渲染成 `1`（`pa_tointeger`／`pa_toboolean` 已覆盖它）
        if state.instance.is_bool(slot.object)
            || Some(state.instance.type_of(slot.object)) != state.instance.type_named("int")
        {
            state.set_message(
                "`pa_tointstring`：这个槽位不是 `int`（`AB-62`；`bool` 走 `pa_tointeger`）",
            );
            return core::ptr::null();
        }
        match state.instance.object_str(slot.object) {
            Ok(text) => {
                if !len.is_null() {
                    // SAFETY: 调用方保证 len 可写。
                    unsafe { *len = text.len() };
                }
                state.view = Some(text.into_bytes());
                match &state.view {
                    Some(bytes) => bytes.as_ptr().cast::<c_char>(),
                    None => core::ptr::null(),
                }
            }
            Err(error) => {
                state.set_message(&exec_error_text(&error));
                core::ptr::null()
            }
        }
    };
    // SAFETY: 调用方保证 state 是 pa_create 交回且尚未销毁的指针；boundary_ptr 只用它回填消息。
    unsafe { boundary_ptr(state, read_view) }
}

/// `pa_tobytes(st, idx, len*)`：字节串的只读**借用**视图（`AB-62`；约定同 [`pa_tostring`]）。
///
/// 非 `bytes` ⇒ `NULL`。返回指针 ⇒ 走 [`boundary_ptr`]（panic 被捕获时给 `NULL`，`CX-11`）。
///
/// # Safety
///
/// 同 [`pa_tostring`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_tobytes(
    state: *mut pa_state,
    index: i32,
    len: *mut usize,
) -> *const c_char {
    // 闭包**写在 `unsafe` 块外**：里面的 `unsafe` 块各自明确（不靠外层继承）。
    let read_view = || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null();
        };
        if state.diagnostic {
            return core::ptr::null();
        }
        let Some(slot) = state.stack.get(index) else {
            return core::ptr::null();
        };
        // ABI 的 `pa_tag` 里**没有** bytes（`AB-62` 也不新增函数／tag）⇒ 用类型面判断；
        // 宿主想知道"是不是 bytes"就用本函数：非 bytes 一定给 `NULL`
        let Some(bytes) = state.instance.bytes_value(slot.object) else {
            return core::ptr::null();
        };
        let owned = bytes.to_vec();
        if !len.is_null() {
            // SAFETY: 调用方保证 len 可写。
            unsafe { *len = owned.len() };
        }
        state.view = Some(owned);
        match &state.view {
            Some(bytes) => bytes.as_ptr().cast::<c_char>(),
            None => core::ptr::null(),
        }
    };
    // SAFETY: 调用方保证 state 是 pa_create 交回且尚未销毁的指针；boundary_ptr 只用它回填消息。
    unsafe { boundary_ptr(state, read_view) }
}

/// **`AB-80`**：一次性把 `p[0..len]` 写回 `idx` 指向的 **`bytearray`** 数据区（栈契约 `—`）。
///
/// 唯一接受**恰好 `bytearray` 类型**的对象（子类也拒绝，与 core `Instance::write_bytearray_at`
/// 同口径）；`bytes`／`memoryview`／非字节类型 ⇒ `PA_ERR_INVALID`。只写数据区、不扩容/不重分配；
/// 范围用 `checked_add`（溢出/越界都拒绝，**不部分写**）；`len == 0` 且 `offset <= 当前长度`
/// ⇒ no-op `PA_OK`；失败写 `pa_errmsg`（`AB-48`）。**不借出 VM 内存**。
///
/// # Safety
///
/// `state` 按 `AB-57` 存活；`p` 在 `len > 0` 时必须可读 `len` 字节（本函数只读、不保留）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_writetobytes(
    state: *mut pa_state,
    index: i32,
    offset: usize,
    p: *const c_void,
    len: usize,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(slot) = state.stack.get(index) else {
            state.set_message("`AB-80`：`idx` 越界");
            return status::PA_ERR_INVALID;
        };
        // **恰好 `bytearray`**（子类拒绝；`bytes` 不可写）。
        let bytearray = state.instance.type_named("bytearray").expect("bytearray 已登记");
        if state.instance.type_of(slot.object) != bytearray {
            let type_name = state.instance.type_name(state.instance.type_of(slot.object)).to_owned();
            state.set_message(&format!(
                "`AB-80`：只接受恰好 `bytearray`（当前是 `{type_name}`；`bytes`/子类/非字节均拒绝）"
            ));
            return status::PA_ERR_INVALID;
        }
        if p.is_null() && len > 0 {
            state.set_message("`AB-80`：`p == NULL` 且 `len > 0`");
            return status::PA_ERR_INVALID;
        }
        let Some(end) = offset.checked_add(len) else {
            state.set_message("`AB-80`：`offset + len` 溢出 usize");
            return status::PA_ERR_INVALID;
        };
        // 当前长度（只用于范围校验；写回仍走 core 的同一把尺）。
        let Some(current) = state.instance.bytes_like_value(slot.object) else {
            state.set_message("`AB-80`：目标不是可写字节对象");
            return status::PA_ERR_INVALID;
        };
        if end > current.len() {
            state.set_message(&format!(
                "`AB-80`：写入范围越界（offset {offset} + len {len} > 长度 {}）",
                current.len()
            ));
            return status::PA_ERR_INVALID;
        }
        let bytes: &[u8] = if len == 0 {
            &[]
        } else {
            // SAFETY: 调用方按 Safety 段保证 p 在 len>0 时可读 len 字节。
            unsafe { core::slice::from_raw_parts(p.cast::<u8>(), len) }
        };
        if !state.instance.write_bytearray_at(slot.object, offset, bytes) {
            state.set_message("`AB-80`：写回失败（目标不是恰好 bytearray 或范围不符）");
            return status::PA_ERR_INVALID;
        }
        status::PA_OK
    })
}

/// `pa_newtable(st)`：新建表（本层就是 `dict`）（+1）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_newtable(state: *mut pa_state) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let dict_type = match state.instance.type_named("dict") {
            Some(ty) => ty,
            None => return status::PA_ERR_RUNTIME,
        };
        let object = state
            .instance
            .alloc(DictObject::new(dict_type, core::cell::RefCell::new(Vec::new())))
            .into_raw()
            .cast::<Header>();
        state.stack.push_owned(object)
    })
}

/// `pa_newlist(st, n)`：新建长度 `n` 的列表（元素为 `None`）（+1）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_newlist(state: *mut pa_state, length: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if length < 0 {
            return status::PA_ERR_INVALID;
        }
        let list_type = match state.instance.type_named("list") {
            Some(ty) => ty,
            None => return status::PA_ERR_RUNTIME,
        };
        let nil = state.instance.singletons().none();
        let mut items: Vec<NonNull<Header>> = Vec::with_capacity(length as usize);
        for _ in 0..length {
            // SAFETY: 单例由实例持有；列表要自己那份。
            unsafe { state.instance.incref_object(nil.as_ptr()) };
            items.push(nil);
        }
        let object = state
            .instance
            .alloc(ListObject::new(list_type, core::cell::RefCell::new(items)))
            .into_raw()
            .cast::<Header>();
        state.stack.push_owned(object)
    })
}

/// **`AB-70`**：`pa_tohandle(st, idx, void **payload_out)`（栈契约 `—`）。
///
/// 栈上 `idx` 指向**宿主对象**（`pa_newtype` 注册的类型或其 Python 子类）⇒ `PA_OK`，
/// `*payload_out` 指向 **VM 分配**的载荷（`AB-58`；`payload_size == 0` ⇒ `NULL`）。
/// **只借出、不转移**（`AB-15`／`AB-17`）：指针在下一次可能触发释放的调用前有效；
/// 宿主**禁止** `free`／`realloc`。
///
/// 失败面：`idx` 越界／`payload_out == NULL`／**栈上不是宿主对象** ⇒ `PA_ERR_INVALID`。
/// **判定"是不是我的句柄"不要用 `pa_type == PA_THANDLE`**：`list`／普通实例也报
/// `PA_THANDLE`（`AB-63`）——这里按"类型是不是宿主布局"如实报错（`AB-22`）。
///
/// # Safety
///
/// 同 [`pa_gettop`]；`payload_out` 必须可写（不可为 `NULL`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_tohandle(
    state: *mut pa_state,
    index: i32,
    payload_out: *mut *mut core::ffi::c_void,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if payload_out.is_null() {
            state.set_message("pa_tohandle：payload_out 不能为 NULL");
            return status::PA_ERR_INVALID;
        }
        let Some(object) = state.stack.get(index).map(|slot| slot.object) else {
            state.set_message("pa_tohandle：栈索引越界");
            return status::PA_ERR_INVALID;
        };
        // SAFETY: 栈槽持有一份引用 ⇒ object 存活；类型对象由注册表持有。
        let type_object = unsafe { object.as_ref() }.ty();
        // SAFETY: 同上。
        let layout = unsafe { type_object.as_ref() };
        if !layout.is_host_layout() {
            state.set_message("pa_tohandle：栈上那一项不是宿主对象句柄（AB-70）");
            return status::PA_ERR_INVALID;
        }
        let payload_size = layout.instance_size().saturating_sub(layout.payload_offset());
        let payload = if payload_size == 0 {
            core::ptr::null_mut()
        } else {
            // SAFETY: 载荷紧跟头部、由 VM 分配（`AB-58`）；本函数只借出指针，不转移所有权。
            unsafe {
                object
                    .as_ptr()
                    .cast::<u8>()
                    .add(layout.payload_offset())
                    .cast::<core::ffi::c_void>()
            }
        };
        // SAFETY: 调用方保证 `payload_out` 可写（上面判过非 NULL）。
        unsafe { *payload_out = payload };
        status::PA_OK
    })
}

/// `pa_retain(st, idx)`：借用 → 持有（`AB-15`）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_retain(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(slot) = state.stack.get(index) else {
            return status::PA_ERR_INVALID;
        };
        if slot.owned {
            return status::PA_OK;
        }
        // SAFETY: 该槽位借用着一份存活引用。
        unsafe { state.instance.incref_object(slot.object.as_ptr()) };
        let _ = state.stack.mark_owned(index);
        status::PA_OK
    })
}

/// `pa_release(st, idx)`：持有 → 释放（`AB-15`）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_release(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(was_owned) = state.stack.mark_borrowed(index) else {
            return status::PA_ERR_INVALID;
        };
        if was_owned {
            let Some(slot) = state.stack.get(index) else {
                return status::PA_ERR_INVALID;
            };
            // SAFETY: 该引用由栈持有，刚转成借用 ⇒ 这里归还。
            unsafe { state.instance.release_object(slot.object.as_ptr()) };
        }
        status::PA_OK
    })
}

// ---- 全局变量（`pa_getglobal`／`pa_setglobal`）----

/// `pa_getglobal(st, name)`：读模块全局（+1）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针；`name` 是 NUL 结尾的 UTF-8。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_getglobal(state: *mut pa_state, name: *const c_char) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        // SAFETY: globals 由本状态持有，存活。
        let mapping = unsafe { &*state.globals.as_ptr().cast::<DictObject>() };
        let position = mapping
            .find_live_position(|key| str_equals(&state.instance, key, &text));
        match position {
            Some(position) => {
                let (_, value) = mapping.entry(position).expect("刚查到的位置");
                // SAFETY: 值由字典持有；栈要自己那份。
                unsafe { state.instance.incref_object(value.as_ptr()) };
                state.stack.push_owned(value)
            }
            None => {
                // **§12.13 #3**：缺失名 ⇒ `PA_ERR_INVALID`（**不压栈**）；原"压 nil"作废。
                state.set_message(&format!("`AB-15`：全局名 `{text}` 不存在"));
                status::PA_ERR_INVALID
            }
        }
    })
}

/// `pa_setglobal(st, name)`：写模块全局（−1）。
///
/// # Safety
///
/// 同 [`pa_getglobal`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_setglobal(state: *mut pa_state, name: *const c_char) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        let Some(slot) = state.stack.pop_slot() else {
            return status::PA_ERR_INVALID;
        };
        // SAFETY: globals 由本状态持有，存活。
        let mapping = unsafe { &*state.globals.as_ptr().cast::<DictObject>() };
        let position = mapping
            .find_live_position(|key| str_equals(&state.instance, key, &text));
        if let Some(position) = position {
            if let Some((old_key, old_value)) = mapping.remove(position) {
                // SAFETY: 旧键值由字典持有。
                unsafe {
                    state.instance.release_object(old_key.as_ptr());
                    state.instance.release_object(old_value.as_ptr());
                }
            }
        }
        // 栈交出那份引用（若槽位是借用，则补一份）
        if !slot.owned {
            // SAFETY: 借用着一份存活引用。
            unsafe { state.instance.incref_object(slot.object.as_ptr()) };
        }
        let key = state.instance.new_str(&text);
        mapping.insert_raw(key, slot.object);
        status::PA_OK
    })
}

// ---- 调用（`pa_call`／`pa_pcall`）与错误（`pa_error`）----

/// `pa_call(st, nargs, nresults)`：调用（−nargs+nresults）。
///
/// 栈上是 `[…, 可调用, 实参…]`；成功后结果替换掉它们（净 `−nargs−1+nresults`）。
/// 异常经状态码 ＋ `pa_errmsg`。
///
/// **`AB-72`**：`nresults` 是**精确**结果数——`0` ⇒ 丢弃结果；`≥1` ⇒ 产出 `nresults` 项
/// （v1 的调用固定产出 1 个结果，其余补 `None`；未来多值通道按"多截、少补 `None`"）。
///
/// 本入口自己走 [`boundary`]（`CX-11`）——公共实现 [`call_inner`] **不含** `catch_unwind`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_call(state: *mut pa_state, nargs: i32, nresults: i32) -> i32 {
    boundary(|| unsafe { call_inner(state, nargs, nresults, false) })
}

/// `pa_pcall(st, nargs, nresults)`：受保护调用（语义同 `pa_call`，显式区分调用点）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pcall(state: *mut pa_state, nargs: i32, nresults: i32) -> i32 {
    boundary(|| unsafe { call_inner(state, nargs, nresults, true) })
}

/// `pa_resume(st, nargs, nresults)`：恢复生成器/协程（`AB-84`，`PA_ABI_MINOR` 15）。
///
/// 栈：`[..., coroutine, arg?]`；`nargs` 只接受 `0`（send `None`）或 `1`（send 值）；
/// `nresults` 必须为 `1`。成功返回 `PA_YIELDED` 或 `PA_COMPLETED`；脚本异常 ⇒ `PA_ERR_RUNTIME`；
/// 中断 ⇒ `PA_ERR_INTERRUPT`；非生成器/协程或已完成的协程 ⇒ `PA_ERR_INVALID`（不改栈）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_resume(state: *mut pa_state, nargs: i32, nresults: i32) -> i32 {
    boundary(|| unsafe { resume_inner(state, nargs, nresults, false) })
}

/// `pa_throw(st, nargs, nresults)`：把异常送回生成器/协程（`AB-85`，`PA_ABI_MINOR` 15）。
///
/// 栈：`[..., coroutine, exception]`；`nargs` 必须为 `1`；其余同 [`pa_resume`]。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_throw(state: *mut pa_state, nargs: i32, nresults: i32) -> i32 {
    boundary(|| unsafe { resume_inner(state, nargs, nresults, true) })
}

/// 判断对象是否是**已跑完**的生成器/协程（只读类型身份＋生成器载荷）。
fn generator_finished(instance: &Instance, object: NonNull<Header>) -> bool {
    let name = instance.type_name(instance.type_of(object));
    if name != "generator" && name != "coroutine" {
        return false;
    }
    // SAFETY: 类型身份已确认；coroutine/generator 共用这一载荷（见 `builtin/generator.rs`）。
    unsafe { (&*object.as_ptr().cast::<pyawa_core::GeneratorObject>()).finished() }
}

fn generator_started(instance: &Instance, object: NonNull<Header>) -> bool {
    let name = instance.type_name(instance.type_of(object));
    if name != "generator" && name != "coroutine" {
        return false;
    }
    // SAFETY: 类型身份已确认。
    unsafe { (&*object.as_ptr().cast::<pyawa_core::GeneratorObject>()).started() }
}

/// 取生成器/协程的目标帧（用于按协程取消 host await）。
fn generator_frame(instance: &Instance, object: NonNull<Header>) -> Option<NonNull<Header>> {
    let name = instance.type_name(instance.type_of(object));
    if name != "generator" && name != "coroutine" {
        return None;
    }
    // SAFETY: 类型身份已确认。
    Some(unsafe { (&*object.as_ptr().cast::<pyawa_core::GeneratorObject>()).frame() })
}

unsafe fn resume_inner(
    state: *mut pa_state,
    nargs: i32,
    nresults: i32,
    throw: bool,
) -> i32 {
    let state = state_or!(state);
    if nresults != 1 || nargs < 0 || (throw && nargs != 1) || (!throw && nargs > 1) {
        return status::PA_ERR_INVALID;
    }
    let nargs = nargs as usize;
    if state.stack.len() < nargs + 1 {
        return status::PA_ERR_INVALID;
    }
    let target = match state.stack.get(-((nargs + 1) as i32)) {
        Some(slot) => slot.object,
        None => return status::PA_ERR_INVALID,
    };
    if generator_finished(&state.instance, target) {
        return status::PA_ERR_INVALID;
    }
    if !throw && nargs == 1 && !generator_started(&state.instance, target) {
        return status::PA_ERR_INVALID;
    }
    // 在调用/出栈前捕获目标帧：`drain_stack` 可能释放协程的最后一份引用，
    // 之后再解引用 `target` 就是 use-after-free（评审修复）。
    let target_frame = generator_frame(&state.instance, target);
    let method_name = if throw { "throw" } else { "send" };
    let method = match pyawa_core::attribute_read(&state.instance, target, method_name) {
        Ok(value) => value,
        Err(_) => return status::PA_ERR_INVALID,
    };
    // 参数：send(None) 或 send(值)；throw 必须带异常对象。
    let mut args: Vec<NonNull<Header>> = Vec::with_capacity(1);
    if nargs == 0 {
        args.push(state.instance.singletons().none());
    } else {
        match state.stack.get(-1) {
            Some(slot) => args.push(slot.object),
            None => {
                // SAFETY: method 是 attribute_read 交回的新引用。
                unsafe { state.instance.release_object(method.as_ptr()) };
                return status::PA_ERR_INVALID;
            }
        }
    }
    let outcome = pyawa_core::call_value(&state.instance, method, &args, &[]);
    // SAFETY: method 由 attribute_read 新引用，call_value 只借用。
    unsafe { state.instance.release_object(method.as_ptr()) };
    // 无论成败，先收掉"协程 + 实参"这段栈。
    let keep = state.stack.len() - nargs - 1;
    drain_stack(state, keep);
    match outcome {
        Ok(result) => {
            state.stack.push_owned(result);
            status::PA_YIELDED
        }
        Err(pyawa_core::ExecError::Raised { exception }) => {
            let exception_type = state.instance.type_of(exception.get());
            let stop = state.instance.type_named("StopIteration");
            if let Some(stop) = stop {
                if state.instance.is_subtype(exception_type, stop) {
                    let value = pyawa_core::attribute_read(&state.instance, exception.get(), "value");
                    let value = match value {
                        Ok(value) => value,
                        Err(_) => state.instance.retain(state.instance.singletons().none()),
                    };
                    state.stack.push_owned(value);
                    return status::PA_COMPLETED;
                }
            }
            if throw {
                if let Some(frame) = target_frame {
                    state.instance.cancel_host_await_for_frame(frame, 2); // THROW
                }
            }
            let message = exception_message(&state.instance, exception.get());
            state.message = std::ffi::CString::new(message).ok();
            status::PA_ERR_RUNTIME
        }
        Err(pyawa_core::ExecError::Interrupted) => {
            if let Some(frame) = target_frame {
                state.instance.cancel_host_await_for_frame(frame, 0); // INTERRUPT
            }
            status::PA_ERR_INTERRUPT
        }
        Err(_) => status::PA_ERR_RUNTIME,
    }
}

/// `pa_call`／`pa_pcall` 的公共实现（`catch_unwind` 由两个入口各自加，`CX-11`）。
unsafe fn call_inner(
    state: *mut pa_state,
    nargs: i32,
    nresults: i32,
    _protected: bool,
) -> i32 {
    let state = state_or!(state);
    if nargs < 0 || nresults < 0 {
        return status::PA_ERR_INVALID;
    }
    let wanted_results = nresults as usize;
    let nargs = nargs as usize;
    if state.stack.len() < nargs + 1 {
        return status::PA_ERR_INVALID;
    }
    // 收集实参（借用视图：先把槽位取出来，调用时 core 会各自 incref）
    let mut args: Vec<NonNull<Header>> = Vec::with_capacity(nargs);
    for offset in 0..nargs {
        let index = -((nargs - offset) as i32);
        match state.stack.get(index) {
            Some(slot) => args.push(slot.object),
            None => return status::PA_ERR_INVALID,
        }
    }
    let callable = match state.stack.get(-((nargs + 1) as i32)) {
        Some(slot) => slot.object,
        None => return status::PA_ERR_INVALID,
    };
    let outcome = pyawa_core::call_value(&state.instance, callable, &args, &[]);
    // 无论成败，先把"可调用 ＋ 实参"这段栈收掉（归还持有的引用）
    let keep = state.stack.len() - nargs - 1;
    drain_stack(state, keep);
    match outcome {
        Ok(result) => {
            // **`AB-72`**：`nresults` 是**精确**结果数——不足补 `None`、超出截断。
            // v1 的调用固定产出 **1** 个结果（多值通道未来才可能产出更多）。
            if wanted_results == 0 {
                // 丢弃结果（栈已收干净；结果那份引用由这里还）。
                // SAFETY: result 是 `call_value` 交回的新引用，尚未进栈。
                unsafe { state.instance.release_object(result.as_ptr()) };
                return status::PA_OK;
            }
            state.stack.push_owned(result);
            let none = state.instance.singletons().none();
            for _ in 1..wanted_results {
                let padding = state.instance.retain(none);
                state.stack.push_owned(padding);
            }
            status::PA_OK
        }
        Err(pyawa_core::ExecError::Raised { exception }) => {
            // 异常不跨边界逃逸（AB-21）：转成状态码 ＋ 可由宿主取回的信息
            let message = exception_message(&state.instance, exception.get());
            state.message = std::ffi::CString::new(message).ok();
            status::PA_ERR_RUNTIME
        }
        Err(pyawa_core::ExecError::Interrupted) => status::PA_ERR_INTERRUPT,
        Err(_) => status::PA_ERR_RUNTIME,
    }
}

/// 取异常实例的类型名 ＋ 消息（供 `pa_errmsg` 用）。
///
/// 参照未捕获报错的尾行是 `str(exception)` 的口径（`KeyError: 'missing'` 的 repr 层也在里面）⇒
/// **一处真相**在 core 的 `executor::exception_uncaught_text`（形态核与 `str` 槽复用都在那边）。
fn exception_message(instance: &Instance, exception: NonNull<Header>) -> String {
    pyawa_core::executor::exception_uncaught_text(instance, exception)
}

/// `pa_error(st, msg)`：宿主主动抛错（信息写进状态，由 `pa_errmsg` 取回）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针；`msg` 是 NUL 结尾的 UTF-8（可为 `NULL`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_error(state: *mut pa_state, msg: *const c_char) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        // SAFETY: 调用方保证 msg 是 NUL 结尾或 NULL。
        let text = unsafe { host::read_c_string(msg, 4096) }
            .unwrap_or_else(|| "宿主主动抛错".to_owned());
        state.message = std::ffi::CString::new(text).ok();
        status::PA_ERR_RUNTIME
    })
}

/// 按文本比较一个键（键必须是 `str`）。
fn str_equals(instance: &Instance, raw: NonNull<Header>, expected: &str) -> bool {
    // SAFETY: 调用方保证 raw 存活。
    if unsafe { raw.as_ref() }.ty() != instance.singletons().str_type() {
        return false;
    }
    // SAFETY: 类型身份已确认。
    unsafe { &*raw.as_ptr().cast::<StrObject>() }.value() == expected
}

// ---- 宿主函数注册（`AB-24`…`AB-26`）----

/// `pa_register(st, name, fn, sig)`：注入宿主函数（`AB-24`／`AB-25`）。
///
/// 宿主函数**经虚拟栈**收发参数：调用时实参逐个压栈，函数返回后**栈顶**就是它的结果
/// （约定见 [`host`] 模块的文档，`pa.h` 里同样写明）。`sig` **必须**提供（`AB-25`）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针；`name` 是 NUL 结尾的 UTF-8；
/// `function` 是有效的 C 函数；`sig` 按 [`host::pa_sig`] 的契约给出。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_register(
    state: *mut pa_state,
    name: *const c_char,
    function: host::PaHostFn,
    sig: *const host::pa_sig,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        // AB-25：禁止无名签名的宿主函数
        // SAFETY: 调用方按契约给出 sig。
        let Some(signature) = (unsafe { host::read_signature(sig) }) else {
            return status::PA_ERR_INVALID;
        };
        // **`AB-52`／M4**：注册时把 `type_expr` 字符串求值成与 `AB-69` 同形的表示
        // （失败 ⇒ `PA_ERR_INVALID`，不静默降级；前向引用延迟 ⇒ 平台类型）。
        let (typed_params, typed_ret, has_declared_types) = match evaluate_pa_sig_types(
            state,
            &signature,
            Some(state.globals),
        ) {
            Ok(evaluated) => evaluated,
            Err(message) => {
                state.set_message(&message);
                return status::PA_ERR_INVALID;
            }
        };
        // SAFETY: 调用方按契约给出 sig。
        let text_signature = unsafe { host::text_signature(&state.instance, sig) };
        let created = create_host_function(state, &text, function, &signature, text_signature);
        // **来源模块**（task-6／缺口2）：`pa_register` 把宿主函数装进**全局命名空间**
        // ⇒ 参照的 `builtin_function_or_method` 口径是 `"builtins"`（与内建 `len` 同档）。
        state
            .instance
            .set_builtin_function_module(created, "builtins");
        // SAFETY: globals 由本状态持有，存活。
        let mapping = unsafe { &*state.globals.as_ptr().cast::<DictObject>() };
        let position = mapping
            .find_live_position(|key| str_equals(&state.instance, key, &text));
        if let Some(position) = position {
            if let Some((old_key, old_value)) = mapping.remove(position) {
                // SAFETY: 旧键值由字典持有。
                unsafe {
                    state.instance.release_object(old_key.as_ptr());
                    state.instance.release_object(old_value.as_ptr());
                }
            }
        }
        // SAFETY: created 由本状态持有；字典要自己那份。
        unsafe { state.instance.incref_object(created.as_ptr()) };
        let key = state.instance.new_str(&text);
        mapping.insert_raw(key, created);
        if has_declared_types {
            register_pa_sig_typed_signature(
                state,
                function,
                typed_params,
                typed_ret,
                signature.flags,
            );
        }
        status::PA_OK
    })
}

/// 造一个**宿主函数对象**并登账（`pa_register` 与 `AB-67` 的 `pa_module_addfunction` 共用一处 ✓）。
fn create_host_function(
    state: &mut pa_state,
    name: &str,
    function: host::PaHostFn,
    signature: &host::Signature,
    text_signature: Option<String>,
) -> NonNull<Header> {
    // 宿主函数对象的类型（每实例一次）
    let host_type = match state.host_function_type {
        Some(ty) => ty,
        None => {
            let ty = state.instance.new_type(
                "host_function",
                core::mem::size_of::<host::HostFunction>(),
                pyawa_core::Slots::new(host_function_dealloc)
                .with_call(host_function_call)
                .with_getattr(host_function_getattr),
            );
            // **`AB-54`**：给"运行期自描述"两条通用成员（`inspect.signature` 的入口）：
            // - `__call__`：上游 `inspect` 对"非内建函数"的签名分支要求
            //   `getattr_static(type(obj), "__call__")` 非空；这里放一个**委托**到 call 槽的
            //   原生方法（也让 `fn.__call__(...)` 与 CPython 一致可用）；
            // - `__text_signature__` 默认 `None`（与 CPython 里"无文本签名的内建函数"同形；
            //   有注册签名时由**对象级旁表**在属性查找里优先投影出字符串）。
            let call_method = state
                .instance
                .alloc(pyawa_core::BuiltinFunctionObject::new(
                    state
                        .instance
                        .type_named("builtin_function_or_method")
                        .expect("引导期已登记"),
                    "__call__",
                    core::cell::Cell::new(host_function_call_method),
                ))
                .into_raw()
                .cast::<Header>();
            state.instance.set_type_attribute(ty, "__call__", call_method);
            // **`__get__`**：宿主函数在类属性里按普通函数绑定；同时让上游 `inspect` 的
            // `ismethoddescriptor(obj)` 成立（它的 `_signature_is_builtin` 对"方法描述符"走
            // `__text_signature__` 分支——本层没有 `getattr_static` 的完整面，这是可靠入口）。
            let descriptor_get = state
                .instance
                .alloc(pyawa_core::BuiltinFunctionObject::new(
                    state
                        .instance
                        .type_named("builtin_function_or_method")
                        .expect("引导期已登记"),
                    "__get__",
                    core::cell::Cell::new(host_function_descriptor_get),
                ))
                .into_raw()
                .cast::<Header>();
            state.instance.set_type_attribute(ty, "__get__", descriptor_get);
            let none = state.instance.retain(state.instance.singletons().none());
            state.instance.set_type_attribute(ty, "__text_signature__", none);
            state.host_function_type = Some(ty);
            ty
        }
    };
    let object = host::HostFunction::new(
        host_type,
        function,
        state as *mut pa_state,
        name.to_owned(),
        signature.ret_expr.clone(),
        signature.params.clone(),
        signature.flags,
    );
    let created = state.instance.alloc_payload(object).cast::<Header>();
    // **`AB-54`**：文本签名是注册信息的**投影**（给运行期 `inspect.signature` 读；与 `.pyi`
    // 无关）。渲染不出诚实文本时 `None` ⇒ 不设，`__text_signature__` 如实是 `None`。
    if let Some(text) = text_signature {
        state.instance.set_text_signature(created, text);
    }
    // 记下来（持有），脚本里按名字就能拿到
    state.host_functions.push(created);
    // `AB-69`：签名必须在**注册后、任何执行前**声明 ⇒ 记下注册时的执行序号。
    state
        .host_function_serials
        .push((function, state.exec_serial));
    // `AB-53`／`AB-54`：注册账本（`.pyi` 导出与运行期读同一份）
    state.registrations.push(export::Registration {
        name: name.to_owned(),
        is_type: false,
        signature: signature.clone(),
        is_final: false,
        has_instance_dict: false,
    });
    created
}

/// 宿主函数对象的 `dealloc`（`OM-11` 的必填槽）。
///
/// # Safety
///
/// 由 `Instance` 在计数归零后调用（`OM-20` ③）。
unsafe fn host_function_dealloc(ptr: *mut Header) {
    // SAFETY: 调用方保证 ptr 是本类型的一个对象，且计数已归零、clear 已跑过。
    drop(unsafe { Box::from_raw(ptr.cast::<host::HostFunction>()) });
}

/// 宿主函数类型的 `__get__`（描述符面）：普通函数语义——绑定实例，类级取用返回自身。
///
/// # Safety
///
/// 契约见 `pyawa_core::NativeFn`。
unsafe fn host_function_descriptor_get(
    instance: &Instance,
    this: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(function) = this else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "descriptor '__get__' for 'host_function' objects needs an argument",
        ));
    };
    match args.first() {
        Some(target) if *target != instance.singletons().none() => {
            // SAFETY: 两者都存活；绑定方法各持一份。
            unsafe {
                instance.incref_object(function.as_ptr());
                instance.incref_object(target.as_ptr());
            }
            let method_type = instance.type_named("method").expect("method 类型已登记");
            let bound = instance.alloc(pyawa_core::MethodObject::new(method_type, function, *target));
            Ok(bound.into_raw().cast::<Header>())
        }
        // `__get__(None, owner)` ⇒ 未绑定，交回函数本身（同普通函数）。
        _ => Ok(instance.retain(function)),
    }
}

/// **`host_function` 的 `getattr` 槽**（2026-11-14）：把 `AB-54` 的 `__text_signature__`
/// 与来源模块 `__module__` 两条旁表投影**下沉到本类型**（先前在 `attribute_lookup` 的通用
/// 热路径上做两条名字比较；移到这里后普通对象属性读不再付那两次比较，见 `attribute.rs` 的注）。
///
/// 其余名字交回 `None`（继续走类型字典／实例字典，既有语义不变）。
///
/// # Safety
///
/// `ptr` 必须是本实例里存活的 `host_function` 对象；`instance` 与之匹配。
unsafe fn host_function_getattr(
    ptr: *mut Header,
    name: &str,
    instance: &Instance,
) -> Option<NonNull<Header>> {
    // SAFETY: 调用方保证 ptr 是本类型的存活对象。
    let object = unsafe { NonNull::new_unchecked(ptr) };
    match name {
        "__module__" => {
            let module = instance
                .builtin_function_module(object)
                .unwrap_or_else(|| "builtins".to_owned());
            Some(instance.new_str(&module))
        }
        // 无注册文本签名的宿主函数与参照同形：属性给 `None`（有签名才给字符串）。
        "__text_signature__" => Some(match instance.text_signature(object) {
            Some(signature) => instance.new_str(&signature),
            None => instance.new_none(),
        }),
        _ => None,
    }
}

/// 宿主函数类型的 `__call__` 方法（`AB-54` 的 `inspect` 入口）：**委托**给 call 槽。
///
/// # Safety
///
/// 契约见 `pyawa_core::NativeFn`。
unsafe fn host_function_call_method(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(object) = bound else {
        return Err(instance.raise_builtin_error("TypeError", "宿主函数 __call__ 缺少 self"));
    };
    // SAFETY: 绑定契约保证 object 是本类型的存活对象。
    unsafe { host_function_call(object.as_ptr(), bound, args, kwargs, instance) }
}

/// 宿主函数对象的 `call` 槽（`OM-11`）：实参压栈 → 调 C 函数 → 栈顶就是结果。
///
/// # Safety
///
/// 契约见 `pyawa_core::CallFn`。
unsafe fn host_function_call(
    ptr: *mut Header,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
    instance: &Instance,
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    // SAFETY: 调用方保证 ptr 是本类型的存活对象。
    let host = unsafe { &*ptr.cast::<host::HostFunction>() };
    if !kwargs.is_empty() {
        return Err(pyawa_core::ExecError::Unsupported {
            opcode: 0,
            what: "宿主函数的关键字实参随后补（先按位置传）",
        });
    }
    let Some(mut state) = NonNull::new(host.state) else {
        return Err(pyawa_core::ExecError::Unsupported {
            opcode: 0,
            what: "宿主函数没有所属实例",
        });
    };
    // SAFETY: state 由注册时记录，仍然有效（宿主必须在使用期间不销毁它）。
    let state_ref = unsafe { state.as_mut() };
    if state_ref.diagnostic {
        return Err(pyawa_core::ExecError::Unsupported {
            opcode: 0,
            what: "诊断实例不能调用宿主函数（AB-56）",
        });
    }
    // **`AB-69` ②**：声明过签名的宿主函数 ⇒ **边界运行期检查**（未声明 ⇒ 与今天完全一致 ✓）。
    let typed_signature = state_ref
        .host_typed_signatures
        .iter()
        .find(|signature| same_host_function(signature.function, host.function_pointer()))
        .cloned();
    if let Some(signature) = &typed_signature {
        let param_flags: Vec<u32> = host.params().iter().map(|param| param.flags).collect();
        if let Err(error) = host_signature::check_arguments(
            instance,
            host.host_name(),
            &param_flags,
            signature,
            args,
        ) {
            return Err(error);
        }
    }
    // 把实参压栈（各持一份），随后交给宿主函数
    for argument in args {
        // SAFETY: 调用方保证实参存活。
        unsafe { instance.incref_object(argument.as_ptr()) };
        let pushed = state_ref.stack.push_owned(*argument);
        if pushed != status::PA_OK {
            // SAFETY: 刚压进去的那份。
            unsafe { instance.release_object(argument.as_ptr()) };
            return Err(pyawa_core::ExecError::Unsupported {
                opcode: 0,
                what: "宿主函数调用时栈越界",
            });
        }
    }
    // AB-26：宿主函数内部的 panic 必须被捕获并转成状态码
    let base = state_ref.stack.len() - args.len();
    // **`AB-67`**：回调期间禁止改模块结构（setup 阶段或两次调用之间才行）——本标志由
    // `pa_add_host_module`／`pa_module_*` 检查；C 侧拿回了错误码，不是 UB ✓。
    state_ref.in_host_callback = true;
    // SAFETY: 由注册时的契约保证 function 有效。
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        (host.function)(host.state)
    }))
    .unwrap_or(status::PA_ERR_RUNTIME);
    state_ref.in_host_callback = false;
    // **`AB-74`**：宿主记录了类型化异常 ⇒ 把它作为 guest 异常重抛（优先于状态码/结果）。
    if let Some(exception) = state_ref.host_exception.take() {
        drain_stack(state_ref, base);
        return Err(pyawa_core::raise_object_public(instance, exception));
    }
    // 收栈：宿主函数把结果留在**栈顶**
    let result = match outcome {
        status::PA_OK => {
            let top = state_ref.stack.get(-1).map(|slot| slot.object);
            match top {
                Some(object) if state_ref.stack.len() > base => {
                    // SAFETY: 栈顶持有／借用一份存活引用。
                    unsafe { instance.incref_object(object.as_ptr()) };
                    // 归还宿主函数留下的那些槽
                    drain_stack(state_ref, base);
                    Some(object)
                }
                _ => {
                    drain_stack(state_ref, base);
                    None
                }
            }
        }
        other => {
            drain_stack(state_ref, base);
            // 宿主主动抛错 ⇒ 转成脚本异常（信息已经由宿主 `pa_error` 写进状态）
            return Err(crate::raise_from_state(state_ref, other));
        }
    };
    match result {
        Some(object) => {
            // **`AB-69` ②**：声明了返回类型 ⇒ 边界也核返回（同样归责插件 ✓）。
            if let Some(signature) = &typed_signature {
                if let Err(error) =
                    host_signature::check_return(instance, host.host_name(), signature, object)
                {
                    // SAFETY: 上面刚为结果加了一份引用；错误路径要还掉。
                    unsafe { instance.release_object(object.as_ptr()) };
                    return Err(error);
                }
            }
            Ok(object)
        }
        None => {
            let nil = instance.singletons().none();
            // SAFETY: 单例由实例持有。
            unsafe { instance.incref_object(nil.as_ptr()) };
            Ok(nil)
        }
    }
}

/// 把宿主函数返回的状态码翻成执行错误（`AB-21`／`AB-22`：异常绝不跨边界逃逸）。
pub(crate) fn raise_from_state(state: &pa_state, status: i32) -> pyawa_core::ExecError {
    match status {
        status::PA_ERR_INTERRUPT => pyawa_core::ExecError::Interrupted,
        status::PA_ERR_MEMORY => {
            state.instance.raise_builtin_error("MemoryError", "宿主报告内存不足")
        }
        status::PA_ERR_NOTIMPLEMENTED => pyawa_core::ExecError::Unsupported {
            opcode: 0,
            what: "宿主未提供该能力槽位（CP-5）",
        },
        status::PA_ERR_INVALID => {
            state.instance.raise_builtin_error("TypeError", "宿主报告用法错误（PA_ERR_INVALID）")
        }
        status::PA_ERR_ABI => {
            state.instance.raise_builtin_error("RuntimeError", "ABI 不兼容（PA_ERR_ABI）")
        }
        status::PA_ERR_SYNTAX => {
            state.instance.raise_builtin_error("SyntaxError", "宿主报告编译期错误")
        }
        _ => {
            // 默认按脚本异常处理：信息从状态的 message 取（宿主可用 `pa_error` 写）
            let message = state
                .message
                .as_ref()
                .map(|text| text.to_string_lossy().into_owned())
                .unwrap_or_else(|| "宿主函数抛出异常".to_owned());
            state.instance.raise_builtin_error("RuntimeError", &message)
        }
    }
}

/// 收回宿主函数留下的栈槽（并把 `base` 之上的都归还）。
fn drain_stack(state: &mut pa_state, base: usize) {
    let dropped = state.stack.truncate(base);
    let instance = &state.instance;
    for slot in dropped {
        if slot.owned {
            // SAFETY: 该引用由栈持有。
            unsafe { instance.release_object(slot.object.as_ptr()) };
        }
    }
}

// ---- 宿主类型注册（`AB-35`…`AB-38`）----

/// `pa_newtype(st, name, dealloc, traverse, sig)`：注册宿主类型（`AB-35`／`AB-36`）。
///
/// **栈契约 `+1`**（`AB-59`）：注册成功后**必须**把**类型对象**压栈（不透明句柄，`AB-14`）——
/// 于是"压一次类型、建多个实例"可行，`pa_newhandle` 的 `type` 参数由此取得。
/// **禁止**回传类型指针；**禁止**另立"注册序号"这类第二套标识。
///
/// - 注册为**真实类型**（`OM-14`：禁止另立一套对象表示）；实例载荷是 [`host::HostObject`]
/// - **必须**提供 `dealloc` 与 `traverse`（`AB-36`）；`traverse` 是"上下文 ＋ 回调"形态
///   （C 侧不能传闭包），宿主对每个直接引用调 `visit(句柄, context)`
/// - **默认可被继承**（`AB-37`）：`sig.flags` 里**没有** `PA_TYPE_FINAL` 即允许继承；
///   宿主对象布局固定 ⇒ 实例字典**另行挂载**（本层用 `mark_external_instance_dict`）
/// - `sig` **必须**提供（`AB-36`：注册必须提供签名）
///
/// **`AB-58`**：`payload_size` 是宿主载荷的字节数，**VM 分配、VM 所有**（宿主禁止 `free`）；
/// `pa_newhandle` 把载荷指针经出参交回，宿主必须在对象对脚本可见之前填完。
/// 注册后该类型同时进**模块全局**（按名字，`pa_getglobal` 可取回）与**栈顶**（`AB-59`）。
///
/// # Safety
///
/// 同 [`pa_register`]；`dealloc`／`traverse` 由宿主提供且必须遵守 `OM-34`…`OM-36`／`AB-58`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_newtype(
    state: *mut pa_state,
    name: *const c_char,
    base_index: i32,
    payload_size: usize,
    // **`AB-36`**：C 的 `NULL` 经 `Option<extern fn>` 的 niche 映射为 `None`（函数指针宿主的
    // 标准 FFI 形态）⇒ 可安全判定并当场拒绝，而不是把 NULL 当可调用指针存下来。
    dealloc: Option<host::PaHostDealloc>,
    traverse: Option<host::PaHostTraverse>,
    sig: *const host::pa_sig,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        // **`AB-36`**：`dealloc`／`traverse` **必须**非 NULL（§12.13 #2：当场拒绝并给消息，
        // 不得拖到 `pa_newhandle` 才以空消息失败）。
        let (Some(dealloc), Some(traverse)) = (dealloc, traverse) else {
            state.set_message(
                "`AB-36`：`pa_newtype` 的 `dealloc`／`traverse` 必须非 NULL（宿主类型必须提供生命周期钩子）",
            );
            return status::PA_ERR_INVALID;
        };
        // **`AB-77`**：`base_index == 0` ⇒ 无基类（`object`）；其余按 `AB-9` 栈索引
        // （正/负均可，0 本来就不是合法栈索引）。基类必须是类型对象且非终态。
        let object_type = state
            .instance
            .type_named("object")
            .expect("object 在引导期已登记");
        let base = if base_index == 0 {
            object_type
        } else {
            let Some(slot) = state.stack.get(base_index) else {
                state.set_message("`AB-77`：`base_index` 越界");
                return status::PA_ERR_INVALID;
            };
            if !state.instance.is_type_object(slot.object) {
                state.set_message("`AB-77`：`base_index` 不是类型对象");
                return status::PA_ERR_INVALID;
            }
            let base = slot.object.cast::<pyawa_core::TypeObject>();
            // SAFETY: 刚判过是类型对象，且由注册表持有。
            if unsafe { base.as_ref() }.is_final() {
                state.set_message("`AB-77`：基类被标记为 `PA_TYPE_FINAL`，不可继承");
                return status::PA_ERR_INVALID;
            }
            base
        };
        // AB-36：注册必须提供签名
        // SAFETY: 调用方按契约给出 sig。
        let Some(signature) = (unsafe { host::read_signature(sig) }) else {
            return status::PA_ERR_INVALID;
        };
        // **`AB-52`／M5**：`pa_newtype` 的 `sig` 字符串也按同一解析器**校验**（坏类型表达式
        // 在注册处即拒绝，`TS-54`）；其构造调用不经宿主函数边界，故只校验、不进 `host_typed_signatures`
        // （`.pyi` 仍用原字符串，`AB-53`）。
        if let Err(message) = evaluate_pa_sig_types(state, &signature, Some(state.globals)) {
            state.set_message(&message);
            return status::PA_ERR_INVALID;
        }
        // `AB-37`：`PA_TYPE_FINAL` 反向选择"不可继承"
        let final_type = signature.flags & host::PA_TYPE_FINAL != 0;
        // `AB-58`：instance_size = 头部 ＋ 宿主载荷
        let Some(instance_size) = payload_size.checked_add(pyawa_core::HEADER_SIZE_BYTES) else {
            return status::PA_ERR_MEMORY;
        };
        // 名字要 `&'static str`（TypeObject::name 的临时形态）：泄漏一份
        let static_name: &'static str = Box::leak(text.clone().into_boxed_str());
        let ty = state.instance.new_type(
            static_name,
            instance_size,
            pyawa_core::Slots::new(host::host_object_dealloc)
                .with_traverse(host::host_object_traverse)
                // `OM-14`／`AB-37`：`tp_dealloc` 得能被 Python 覆写（`__del__`）⇒ 挂 Python 级终结器
                .with_finalize(pyawa_core::python_level_finalize),
        );
        // **`AB-77`**：真实继承（覆盖 `new_type` 默认挂的 `object`）；MRO 由 C3 重算。
        if base != object_type
            && state
                .instance
                .register_bases(ty, vec![base])
                .is_none()
        {
            state.set_message("`AB-77`：基类 MRO 不一致（C3 失败）");
            return status::PA_ERR_INVALID;
        }
        // SAFETY: ty 由注册表持有。
        let info = unsafe { ty.as_ref() };
        // `AB-58`／`OM-14`：宿主的 dealloc／traverse 记在**类型对象**上（子类天然共享）
        info.set_host_hooks(dealloc, traverse);
        // `AB-37`：宿主对象布局固定 ⇒ 实例字典**另行挂载**（头部那一格）
        info.mark_external_instance_dict();
        // `PA_TYPE_FINAL`：不可继承（`AB-37`）——记在类型标志上，类创建时据此拒绝
        if final_type {
            info.mark_final();
        }
        // `AB-53`／`AB-54`：注册账本
        state.registrations.push(export::Registration {
            name: text.clone(),
            is_type: true,
            signature: signature.clone(),
            is_final: final_type,
            has_instance_dict: true,
        });
        state.host_types.push(host::RegisteredType {
            ty,
            payload_size,
            dealloc,
            traverse,
        });
        // 注册进模块全局（按名字）：宿主也能按名字取回（`pa_getglobal`）
        set_global_value(state, &text, ty.cast::<Header>());
        // **`AB-59`**：注册成功后**必须**把**类型对象**压栈（不透明句柄）⇒ 栈契约 `+1`。
        // 压一次就能建多个实例；也堵住"注册了却拿不到类型"的缺口。
        let type_value = state.instance.type_value(ty);
        state.stack.push_owned(type_value)
    })
}

/// **`AB-58`**：`pa_newhandle(st, type, void **payload_out)`（栈契约 `+1`）。
///
/// 新建该宿主类型的一个实例并压栈；`*payload_out` 指向 **VM 分配**的 `payload_size` 字节
/// （`payload_size == 0` 时为 `NULL`）。载荷**归 VM 所有**：宿主要填就必须在对象**对脚本可见
/// 之前**填完，**禁止** `free`／`realloc`。
///
/// **`type` 怎么给**（**`AB-59` 已裁定**）：按 `AB-9` 的**栈索引**给（正索引自底、负索引自顶），
/// 指向一个**类型对象**句柄；该槽**不消耗**（宿主负责 pop，`AB-11`），函数只再压入新实例。
/// 类型从哪里来：`pa_newtype` 注册成功时已经把它压栈（`+1`），宿主也可以先
/// `pa_getglobal(st, "Widget")` 取回。**禁止**传类型指针、**禁止**另立"注册序号"。
///
/// # Safety
///
/// 同 [`pa_gettop`]；`index` 指向本实例的一个类型对象；`payload_out` 可写或为 `NULL`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_newhandle(
    state: *mut pa_state,
    index: i32,
    payload_out: *mut *mut c_void,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(object) = state.stack.get(index).map(|slot| slot.object) else {
            state.set_message("`AB-59`：`pa_newhandle` 的 `type_index` 越界");
            return status::PA_ERR_INVALID;
        };
        let Some(type_object) = state.instance.as_type(object) else {
            state.set_message("`AB-59`：`pa_newhandle` 的 `type_index` 不是类型对象");
            return status::PA_ERR_INVALID;
        };
        // SAFETY: type_object 由注册表持有。
        if !unsafe { type_object.as_ref() }.is_host_layout() {
            state.set_message(
                "`AB-58`：该类型不是 `pa_newtype` 注册的宿主类型（缺 `dealloc`／`traverse` 或非宿主布局）",
            );
            return status::PA_ERR_INVALID;
        }
        let (created, payload) = state.instance.alloc_host_object(type_object);
        if !payload_out.is_null() {
            // SAFETY: 调用方保证可写；`AB-58`：尺寸为 0 时给 NULL。
            unsafe {
                *payload_out = match payload {
                    Some(pointer) => pointer.as_ptr().cast::<c_void>(),
                    None => core::ptr::null_mut(),
                };
            }
        }
        state.stack.push_owned(created)
    })
}

/// 把某个值放进模块全局（**新增一份引用**交给全局表）。
fn set_global_value(state: &mut pa_state, name: &str, value: NonNull<Header>) {
    // SAFETY: globals 由本状态持有，存活。
    let mapping = unsafe { &*state.globals.as_ptr().cast::<DictObject>() };
    let position = mapping
        .find_live_position(|key| str_equals(&state.instance, key, name));
    if let Some(position) = position {
        if let Some((old_key, old_value)) = mapping.remove(position) {
            // SAFETY: 旧键值由字典持有。
            unsafe {
                state.instance.release_object(old_key.as_ptr());
                state.instance.release_object(old_value.as_ptr());
            }
        }
    }
    // SAFETY: value 由调用方保证存活；全局表要自己那份。
    unsafe { state.instance.incref_object(value.as_ptr()) };
    let key = state.instance.new_str(name);
    mapping.insert_raw(key, value);
}

// ---- 属性与下标（`pa_getfield`／`pa_setfield`／`pa_gettable`／`pa_settable`／
// ---- `pa_rawget`／`pa_rawset`）----
//
// 语义引核心：`getfield`／`setfield` 走 `OM-11` 的 `getattr`／`setattr`（`TS` §8），
// `gettable`／`settable` 走 `BC-39` 的 `NB_SUBSCR` ／ `STORE_SUBSCR`，
// `rawget`／`rawset` **不触发槽位**（本层：直接走容器的内部表，不走任何协议）。

/// `pa_getfield(st, idx, name)`：属性访问（±1：**就地替换**栈顶那一项）。
///
/// # Safety
///
/// 同 [`pa_gettop`]；`name` 是 NUL 结尾的 UTF-8。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_getfield(
    state: *mut pa_state,
    index: i32,
    name: *const c_char,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        let Some(object) = state.stack.get(index).map(|slot| slot.object) else {
            return status::PA_ERR_INVALID;
        };
        match pyawa_core::attribute_read(&state.instance, object, &text) {
            Ok(value) => replace_top(&mut state.stack, &state.instance, value),
            Err(pyawa_core::ExecError::Raised { exception }) => {
                state.message = std::ffi::CString::new(exception_message(&state.instance, exception.get())).ok();
                status::PA_ERR_RUNTIME
            }
            Err(_) => status::PA_ERR_RUNTIME,
        }
    })
}

/// `pa_setfield(st, idx, name)`：属性写入。
///
/// 栈上是 `[值(TOS), …]`，对象在 `index` 处；写入后**弹掉 TOS**（净 −1）。
///
/// > 规格 §15.3 把这一行的栈契约记为 `±1`（就地替换）；本实现按自然语义取 **−1**
/// > （值在栈顶、写入即消耗），差异写进 `README.md`。
///
/// # Safety
///
/// 同 [`pa_getfield`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_setfield(
    state: *mut pa_state,
    index: i32,
    name: *const c_char,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        let Some(object) = state.stack.get(index).map(|slot| slot.object) else {
            return status::PA_ERR_INVALID;
        };
        let Some(value) = state.stack.get(-1).map(|slot| slot.object) else {
            return status::PA_ERR_INVALID;
        };
        let outcome = pyawa_core::attribute_write(&state.instance, object, &text, value);
        // 值被消耗：弹掉 TOS（归还它持有的引用）
        if let Some(slot) = state.stack.pop_slot() {
            if slot.owned {
                // SAFETY: 该引用由栈持有。
                unsafe { state.instance.release_object(slot.object.as_ptr()) };
            }
        }
        match outcome {
            Ok(()) => status::PA_OK,
            Err(pyawa_core::ExecError::Raised { exception }) => {
                state.message =
                    std::ffi::CString::new(exception_message(&state.instance, exception.get())).ok();
                status::PA_ERR_RUNTIME
            }
            Err(_) => status::PA_ERR_RUNTIME,
        }
    })
}

/// `pa_gettable(st, idx)`：下标访问（±1：**就地替换**栈顶那一项；键在栈顶、容器在 `idx`）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_gettable(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(container) = state.stack.get(index).map(|slot| slot.object) else {
            return status::PA_ERR_INVALID;
        };
        let Some(key) = state.stack.get(-1).map(|slot| slot.object) else {
            return status::PA_ERR_INVALID;
        };
        match pyawa_core::subscript_read(&state.instance, container, key) {
            Ok(value) => {
                // 键被消耗（下标读取把键弹出），值就地放上
                if let Some(slot) = state.stack.pop_slot() {
                    if slot.owned {
                        // SAFETY: 该引用由栈持有。
                        unsafe { state.instance.release_object(slot.object.as_ptr()) };
                    }
                }
                state.stack.push_owned(value)
            }
            Err(pyawa_core::ExecError::Raised { exception }) => {
                state.message =
                    std::ffi::CString::new(exception_message(&state.instance, exception.get())).ok();
                status::PA_ERR_RUNTIME
            }
            Err(_) => status::PA_ERR_RUNTIME,
        }
    })
}

/// `pa_settable(st, idx)`：下标写入。
///
/// 栈上是 `[…, 容器(idx), 键, 值(TOS)]`；写入后**键与值都被消耗**（净 −2）——
/// 与 `STORE_SUBSCR` 的三元形状一致（`BC-39`）。
///
/// > 规格 §15.3 把这一行记为 `±1`（就地替换）；本实现按自然语义取 **−2**，差异见 `README.md`。
///
/// 本入口自己走 [`boundary`]（`CX-11`）——公共实现 [`settable_inner`] **不含** `catch_unwind`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_settable(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { settable_inner(state, index) })
}

/// `pa_rawset`／`pa_settable` 的公共实现（`catch_unwind` 由两个入口各自加，`CX-11`）。
///
/// 本层的 `subscript_write` 与"raw"目前是同一条路（协议槽位尚未接线），故 `pa_rawset`
/// 暂时等同 `pa_settable`——**不是**"忽略语义"，README 里写明这一点。
unsafe fn settable_inner(state: *mut pa_state, index: i32) -> i32 {
    let state = state_or!(state);
    let Some(container) = state.stack.get(index).map(|slot| slot.object) else {
        return status::PA_ERR_INVALID;
    };
    let Some(value) = state.stack.get(-1).map(|slot| slot.object) else {
        return status::PA_ERR_INVALID;
    };
    let Some(key) = state.stack.get(-2).map(|slot| slot.object) else {
        return status::PA_ERR_INVALID;
    };
    let outcome = pyawa_core::subscript_write(&state.instance, container, key, value);
    // 键与值都被消耗
    for _ in 0..2 {
        if let Some(slot) = state.stack.pop_slot() {
            if slot.owned {
                // SAFETY: 该引用由栈持有。
                unsafe { state.instance.release_object(slot.object.as_ptr()) };
            }
        }
    }
    match outcome {
        Ok(()) => status::PA_OK,
        Err(pyawa_core::ExecError::Raised { exception }) => {
            state.message =
                std::ffi::CString::new(exception_message(&state.instance, exception.get())).ok();
            status::PA_ERR_RUNTIME
        }
        Err(_) => status::PA_ERR_RUNTIME,
    }
}

/// `pa_rawget(st, idx)`：下标访问但**不触发槽位**（本层：只认 `dict`／`list` 的内部表）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_rawget(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(container) = state.stack.get(index).map(|slot| slot.object) else {
            return status::PA_ERR_INVALID;
        };
        let Some(key) = state.stack.get(-1).map(|slot| slot.object) else {
            return status::PA_ERR_INVALID;
        };
        // **只认 `dict`**（`raw` 语义）：不是 dict ⇒ 如实报用法错误（既有口径，`PA_ERR_INVALID`）。
        // SAFETY: container 是栈上的存活对象。
        let container_type = unsafe { container.as_ref() }.ty();
        if Some(container_type) != state.instance.type_named("dict") {
            return status::PA_ERR_INVALID;
        }
        let outcome = raw_lookup(&state.instance, container, key);
        match outcome {
            Ok(Some(value)) => {
                if let Some(slot) = state.stack.pop_slot() {
                    if slot.owned {
                        // SAFETY: 该引用由栈持有。
                        unsafe { state.instance.release_object(slot.object.as_ptr()) };
                    }
                }
                // SAFETY: value 由容器持有，栈要自己那份。
                unsafe { state.instance.incref_object(value.as_ptr()) };
                state.stack.push_owned(value)
            }
            Ok(None) => {
                // 没有这个键：按 nil 放上（不触发任何协议）
                if let Some(slot) = state.stack.pop_slot() {
                    if slot.owned {
                        // SAFETY: 该引用由栈持有。
                        unsafe { state.instance.release_object(slot.object.as_ptr()) };
                    }
                }
                let nil = state.instance.singletons().none();
                // SAFETY: 单例由实例持有。
                unsafe { state.instance.incref_object(nil.as_ptr()) };
                state.stack.push_owned(nil)
            }
            Err(pyawa_core::ExecError::Raised { exception }) => {
                state.message =
                    std::ffi::CString::new(exception_message(&state.instance, exception.get())).ok();
                status::PA_ERR_RUNTIME
            }
            Err(_) => status::PA_ERR_RUNTIME,
        }
    })
}

/// `pa_rawset(st, idx)`：下标写入但**不触发槽位**（栈同 `pa_settable`，键值都消耗）。
///
/// 本入口自己走 [`boundary`]（`CX-11`）；实现与 `pa_settable` 共用 [`settable_inner`]
/// （本层的"raw"与 `subscript_write` 目前是同一条路——**不是**忽略语义）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_rawset(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { settable_inner(state, index) })
}

/// `raw` 语义的查表：只认 `dict`（`list` 的整数下标随后补），不触发任何协议。
fn raw_lookup(
    instance: &Instance,
    container: NonNull<Header>,
    key: NonNull<Header>,
) -> Result<Option<NonNull<Header>>, pyawa_core::ExecError> {
    // 调用方（`pa_rawget`）已核过是 `dict`。
    // SAFETY: 类型身份已确认。
    let mapping = unsafe { &*container.as_ptr().cast::<DictObject>() };
    for (existing, value) in mapping.entries() {
        if pyawa_core::values_equal_public(instance, existing, key)? {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

/// 把栈顶那一项换成 `value`（**就地替换**，`AB-47` 的 `±1`）。
fn replace_top(stack: &mut VirtualStack, instance: &Instance, value: NonNull<Header>) -> i32 {
    if stack.is_empty() {
        return stack.push_owned(value);
    }
    match stack.pop_slot() {
        Some(slot) => {
            if slot.owned {
                // SAFETY: 该引用由栈持有。
                unsafe { instance.release_object(slot.object.as_ptr()) };
            }
            stack.push_owned(value)
        }
        None => stack.push_owned(value),
    }
}

// ---- 能力接口注册（`AB-32`…`AB-34`）----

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

/// 一个域的注册状态。
#[derive(Clone, Copy)]
pub struct CapabilitySlot {
    /// 宿主给的 vtable 指针（`AB-32`：形状引 `CP-`；本层只存，不解释）。
    pub implementation: *const c_void,
    /// **`CP-25`**：异步分类；`None` ＝ 尚未声明（那时**禁止**注册实现）。
    pub classification: Option<i32>,
}

impl Default for CapabilitySlot {
    fn default() -> Self {
        Self {
            implementation: core::ptr::null(),
            classification: None,
        }
    }
}

/// `pa_setcapability_async(st, domain, cls)`：**声明**某个域的异步分类（`AB-34`／`CP-25`）。
///
/// 取值只有 [`capability::PA_ASYNC_OK`]／[`capability::PA_ASYNC_NO`]（`CP-37`：按域二值，
/// **禁止**域内混合）；**缺失即注册失败**，**禁止**落默认值。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_setcapability_async(
    state: *mut pa_state,
    domain: i32,
    classification: i32,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(index) = capability::index_of(domain) else {
            return status::PA_ERR_INVALID;
        };
        if classification != capability::PA_ASYNC_OK
            && classification != capability::PA_ASYNC_NO
        {
            return status::PA_ERR_INVALID;
        }
        state.capabilities[index].classification = Some(classification);
        // 同步下发到实例（`AB-33`：能力是**每实例**的；通道的消费方是 VM ✓）
        let implementation = state.capabilities[index].implementation;
        state.instance.set_capability(index, implementation, Some(classification));
        status::PA_OK
    })
}

/// `pa_setcapability(st, domain, impl)`：注册某个域的实现（`AB-32`／`AB-33`）。
///
/// `impl` 是该域的 vtable 指针；`impl == NULL` 表示该域**整域未实现**（`CP-2`：调用时报"未实现"，
/// **禁止**在创建实例时拒绝）。
///
/// **`CP-30`**：非 `NULL` 时**注册即校验**宿主 vtable 的公共头 `(version, size)`（所有域同一布局）：
///
/// - `size` 必须 `>=` [`PA_CAPABILITY_HEADER_SIZE`] 且 `<=` [`PA_CAPABILITY_MAX_SIZE`]；
/// - `version` 按 `AB-41` 判定（见 [`capability_version_compatible`]）：**主版本不符**／
///   宿主次版本**高于**运行时 ⇒ 注册失败；宿主的**同主、次版本较低** ⇒ 允许（旧宿主仍可用）。
///
/// 失败返回 [`status::PA_ERR_ABI`]（`AB-40`：ABI 版本或尺寸不兼容），并把**可诊断的原因**写进
/// 实例消息（宿主用 `pa_errmsg` 取回）；**不改动**已注册的旧实现（失败不落半截状态）。
///
/// **`CP-25`**：该域若尚未显式声明异步分类，注册**必须失败**（`T-AB-6`）——默认值就是数据竞争。
///
/// **0 哨兵不进注册路径**：`CpFsVtable::UNIMPLEMENTED` 一类"未填"表是**内部默认值**（`version: 0`），
/// 它们不该经本入口注册；真 host 必须把 `version` 填成 `PA_ABI_VERSION`、`size` 填成自己的结构体字节数。
///
/// # Safety
///
/// 同 [`pa_gettop`]；`implementation` 指向宿主的 vtable（生命周期由宿主负责，且在本次调用期间
/// 至少可读公共头 [`PA_CAPABILITY_HEADER_SIZE`] 字节）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_setcapability(
    state: *mut pa_state,
    domain: i32,
    implementation: *const c_void,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(index) = capability::index_of(domain) else {
            return status::PA_ERR_INVALID;
        };
        if state.capabilities[index].classification.is_none() {
            // `CP-25`：缺失即注册失败，禁止默认值
            return status::PA_ERR_INVALID;
        }
        // `CP-30`：注册时校验 vtable 公共头（`NULL` ＝ 整域未实现 ⇒ 不解释、直接放行，CP-2）。
        if !implementation.is_null() {
            // SAFETY: 宿主按本函数 Safety 段保证指针有效、至少可读公共头 8 字节。
            let (host_version, host_size) = unsafe { capability_header(implementation) };
            if let Err(reason) = validate_capability_header(host_version, host_size) {
                state.set_message(&format!(
                    "能力域 {domain} 注册失败（CP-30／AB-41）：{reason}"
                ));
                return status::PA_ERR_ABI;
            }
        }
        state.capabilities[index].implementation = implementation;
        state
            .instance
            .set_capability(index, implementation, state.capabilities[index].classification);
        status::PA_OK
    })
}
