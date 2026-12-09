//! `DESIGN-JIT` §4.4 的 v1 可编译谓词（`P1`–`P7`）。
//!
//! 这里**只判定**：每个函数都只读 `Instance`／`CodeObject`／`Frame` 的**公开面**，
//! 不碰 `pub(crate)`、不推断任何对象载荷布局（`OM-6`／§4.4 末尾那条）。

use std::sync::OnceLock;

use pyawa_core::opcode::{inline_cache_entries, opcode};
use pyawa_core::{CodeObject, Frame, Instance};

/// `CPython` 的 `CO_GENERATOR` 位：置位的 code 属于生成器／协程（`compile.rs` 同口径）。
const CO_GENERATOR: u32 = 0x20;

/// 一条谓词没通过的原因。报告与 trace 都按这个分类（不再细分到单条指令）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockReason {
    /// `P2`：非空异常表。
    ExceptionTable,
    /// `P3`：含调用／生成器族指令。
    CallsOrGenerators,
    /// `P4`：含 `RAISE_VARARGS`。
    Raise,
    /// `P5`：生成器／协程帧。
    Generator,
    /// `P6`：跟踪／性能分析开着。
    Tracing,
    /// `P7`：局部变量落在名字空间（dict）上。
    NamespaceLocals,
}

impl BlockReason {
    /// 报告里用的中文短标签（一处真相：trace 行与退出台账都取这里）。
    pub fn label(self) -> &'static str {
        match self {
            BlockReason::ExceptionTable => "有异常表",
            BlockReason::CallsOrGenerators => "含 CALL／SEND／YIELD_VALUE／RETURN_GENERATOR",
            BlockReason::Raise => "含 RAISE_VARARGS",
            BlockReason::Generator => "生成器／协程帧",
            BlockReason::Tracing => "跟踪／性能分析开着",
            BlockReason::NamespaceLocals => "局部变量在名字空间上",
        }
    }
}

/// `P1`：帧起点且未挂起（中途接缝是第三种变体，v1 不认）。
pub fn at_frame_start(frame: &Frame) -> bool {
    frame.instruction_pointer() == 0 && !frame.is_suspended()
}

/// `P2`–`P5`：只由 `CodeObject` 的形状决定 ⇒ 同一个 code 判一次就够（调用方缓存）。
///
/// 顺序即 §4.4 的表序；报告里因此拿到的是**第一个**拦下的原因。
pub fn shape_obstacle(code: &CodeObject) -> Option<BlockReason> {
    if !code.exceptiontable().is_empty() {
        return Some(BlockReason::ExceptionTable);
    }
    if contains_banned(code.code(), banned_calls()) {
        return Some(BlockReason::CallsOrGenerators);
    }
    if contains_banned(code.code(), banned_raise()) {
        return Some(BlockReason::Raise);
    }
    if code.flags() & CO_GENERATOR != 0 {
        return Some(BlockReason::Generator);
    }
    None
}

/// `P6`／`P7`：依赖实例与帧的**当下**状态（`settrace` 可以随时开关，`namespace` 也可以
/// 出现在同一份 code 的不同帧上）⇒ 每次进帧都要重看，不能缓存。
pub fn frame_obstacle(instance: &Instance, frame: &Frame) -> Option<BlockReason> {
    if instance.global_trace().is_some()
        || instance.global_profile().is_some()
        || frame.trace_active()
    {
        return Some(BlockReason::Tracing);
    }
    if frame.namespace().is_some() {
        return Some(BlockReason::NamespaceLocals);
    }
    None
}

/// 在码元里找任一被禁指令。
///
/// 步进按 `BC-35` 的 inline cache 宽度走：cache 槽里是 `0`（`CACHE`），按码元逐个看也不会
/// 误判，但走宽度更贴解码器的真实边界，也让「码元被截断」时自然停下。
fn contains_banned(bytes: &[u8], banned: &[u16]) -> bool {
    let mut offset = 0;
    while offset + 1 < bytes.len() {
        let op = u16::from(bytes[offset]);
        if banned.contains(&op) {
            return true;
        }
        // 每码元 2 字节（`BC-33`）：指令本身 + `inline_cache_entries` 个 cache 槽。
        offset += (1 + inline_cache_entries(op) as usize) * 2;
    }
    false
}

/// `BC-38`：名字 → 编号；表由生成器导出，缺项即说明基线被改坏了。
fn opcode_id(name: &str) -> u16 {
    opcode(name).expect("BC-38：指令表必须含该指令")
}

/// `P3` 的禁词表（含 inline cache 的 `CALL` 一族与生成器族）。
fn banned_calls() -> &'static [u16] {
    static BANNED: OnceLock<Vec<u16>> = OnceLock::new();
    BANNED.get_or_init(|| {
        ["CALL", "CALL_KW", "CALL_FUNCTION_EX", "SEND", "YIELD_VALUE", "RETURN_GENERATOR"]
            .iter()
            .map(|name| opcode_id(name))
            .collect()
    })
}

/// `P4` 的禁词表。
fn banned_raise() -> &'static [u16] {
    static BANNED: OnceLock<Vec<u16>> = OnceLock::new();
    BANNED.get_or_init(|| vec![opcode_id("RAISE_VARARGS")])
}
