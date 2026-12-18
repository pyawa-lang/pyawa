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

pub use stack::tag;
use stack::{tag_of, truthy, VirtualStack};

// ---- 状态码（`AB-19`／`AB-20`）----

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

