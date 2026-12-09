//! **`ADR-006`** 的 JIT 线。**阶段 2**：只做热点计数与 `DESIGN-JIT` §4.4 的可编译谓词判定，
//! **不生成任何机器码** —— 入口恒返回 [`pyawa_core::JitOutcome::Fallback`] ⇒ 装了也与纯解释器
//! 逐字节相同（`G1`）。
//!
//! 三条开关（默认全关，`G6`：关态连台账都不建）：
//!
//! | 环境变量 | 作用 |
//! |---|---|
//! | `PYAWA_JIT=1` | 装入口（开始计数与判定） |
//! | `PYAWA_NO_JIT=1` | **优先级最高**：不装入口，零 JIT 分配 |
//! | `PYAWA_JIT_TRACE=1` | 把台账打到 `stderr`（`U7`：不进仓库、不影响被测程序的 stdout） |
//!
//! 台账的落点与理由见 `docs/DESIGN-JIT.md` §4.6（方案 A：本 crate 内的 `thread_local!` 表）。

use std::io::Write;

use pyawa_core::{CodeObject, Frame, Instance, JitEntryFn, JitOutcome};

mod ledger;
mod predicate;

pub use ledger::{EntryView, clear, entries};
pub use predicate::BlockReason;

/// 装 JIT 入口。返回**是否真的装了**（组合根据此决定退出前要不要打台账）。
///
/// 关态语义（`G6`）：没开 `PYAWA_JIT`、或开了 `PYAWA_NO_JIT` ⇒ 不碰 `Instance`、不建表、
/// 不分配任何东西，返回 `false`。
pub fn install(instance: &Instance) -> bool {
    if !enabled_from_env(env_set("PYAWA_NO_JIT"), env_set("PYAWA_JIT")) {
        return false;
    }
    instance.set_jit_entry(Some(jit_entry()));
    true
}

/// 给宿主／测试直接装入口用的函数指针（跳过环境变量）。语义同 [`install`] 装上的那一个。
pub fn jit_entry() -> JitEntryFn {
    entry
}

/// 把台账写到 `out`（组合根在进程退出前调；阶段 2 的验收就是看这张表）。
///
/// 只读：不改变任何计数；没有记录时也打一行表头，方便区分「装了但没跑到帧」与「没装」。
pub fn write_report(out: &mut dyn Write) -> std::io::Result<()> {
    ledger::write_report(out)
}

/// `PYAWA_JIT_TRACE=1` 是否开着（trace 行与退出台账都受它控制；组合根也用它决定要不要打）。
pub fn trace_requested() -> bool {
    env_set("PYAWA_JIT_TRACE")
}

/// 开关的**优先级**：`NO_JIT` 压过 `JIT`（`G6` 要求关态零分配，不能靠调用顺序保证）。
fn enabled_from_env(no_jit: bool, jit: bool) -> bool {
    !no_jit && jit
}

/// 环境变量是否被设过（只看存在性；空串也算设过，与 `PYAWA_NO_JIT` 的既有口径一致）。
fn env_set(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

/// JIT 入口：**帧起点**才判一次（`DESIGN-JIT` §4.3）。阶段 2 永远 `Fallback`。
///
/// 判定的两个后果都只落在台账里：能编译的帧计数（热点），不能编译的帧记下**第一个**
/// 拦下它的原因（§4.4 的顺序）。**不改帧、不改 ip、不动值栈**。
fn entry<'a>(instance: &'a Instance, code: &CodeObject, frame: &Frame) -> JitOutcome<'a> {
    if !predicate::at_frame_start(frame) {
        // `P1` 不满足 ⇒ 连台账都不碰（§4.4 的"不计数"：别把不可编译的帧反复记）。
        return JitOutcome::Fallback;
    }
    ledger::observe(instance, code, frame);
    JitOutcome::Fallback
}

#[cfg(test)]
mod tests {
    use super::enabled_from_env;

    /// `G6` 的口径：`NO_JIT` 压过 `JIT`；两个都没设才是关。
    #[test]
    fn no_jit_wins_over_jit() {
        assert!(!enabled_from_env(true, false));
        assert!(!enabled_from_env(true, true), "`PYAWA_NO_JIT=1` 必须压过 `PYAWA_JIT=1`");
        assert!(!enabled_from_env(false, false), "默认关");
        assert!(enabled_from_env(false, true));
    }
}
