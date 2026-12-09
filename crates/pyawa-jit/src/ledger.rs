//! 阶段 2 的台账：`jit_token` → 执行次数与最近一次判定。
//!
//! 落点按 `DESIGN-JIT` §4.6 方案 A：`thread_local!` 私有表、以 `jit_token` 为索引。
//! `Instance` 是 `!Sync`，且 `AB-64` 禁止宿主跨线程并发进入同一实例 ⇒ 同一实例的执行都在
//! 一个线程上，每线程一份表就够，不需要锁，也不跨实例共享。
//!
//! 本模块**不碰**可执行内存：阶段 2 连代码缓存都还没有。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Write;

use pyawa_core::{CodeObject, Frame, Instance};

use crate::predicate::{self, BlockReason};

thread_local! {
    /// 下一个可分配的令牌（0 保留为「未分配」，见 `ADR-006`）。
    static NEXT_TOKEN: Cell<u32> = const { Cell::new(0) };
    /// 本线程的台账；按令牌惰性建项（`CodeObject` 消亡时**不**回收，见 §4.6 第 1 条）。
    static LEDGER: RefCell<HashMap<u32, Record>> = RefCell::new(HashMap::new());
}

/// 一个 code object 的形状判定结果（`P2`–`P5` 只判一次）。
#[derive(Clone, Copy)]
enum Shape {
    /// 还没判过。
    Unknown,
    /// 形状上就不能编译（原因保持不变）。
    Blocked(BlockReason),
    /// 形状上没问题（`P6`／`P7` 仍要每次看）。
    Clear,
}

/// 台账里的一行。
struct Record {
    /// `co_qualname`（报告里认人用的第一列）。
    name: String,
    /// `co_filename`。
    filename: String,
    /// `co_firstlineno`（报告里写 `文件:行`）。
    first_line: usize,
    /// 通过全部谓词的帧次数（热点计数的口径）。
    executions: u64,
    /// `P2`–`P5` 的缓存结论。
    shape: Shape,
    /// 最近一次拦下的原因（`None` ⇒ 这一次全部通过）。
    obstacle: Option<BlockReason>,
    /// 是否已经打过 trace 行（首见即打，之后只在退出台账里汇总）。
    seen: bool,
}

impl Record {
    /// 首次见到这个 code 时建项：只抄身份信息，**不判**（判定留给调用方，便于缓存形状）。
    fn new(code: &CodeObject) -> Self {
        Record {
            name: code.qualname().to_owned(),
            filename: code.filename().to_owned(),
            first_line: code.firstlineno(),
            executions: 0,
            shape: Shape::Unknown,
            obstacle: None,
            seen: false,
        }
    }

    /// 报告里那一行（trace 行与退出台账同形，只差缩进）。
    fn render(&self, token: u32) -> String {
        render_line(
            token,
            &self.name,
            &self.filename,
            self.first_line,
            self.executions,
            self.obstacle,
        )
    }
}

/// 台账一行的**唯一**格式（trace 与退出报告共用；差一个缩进）。
fn render_line(
    token: u32,
    name: &str,
    filename: &str,
    first_line: usize,
    executions: u64,
    obstacle: Option<BlockReason>,
) -> String {
    let verdict = match obstacle {
        None => "可编译（阶段 2 未编译）".to_owned(),
        Some(reason) => format!("拦下：{}", reason.label()),
    };
    format!(
        "#{token} {name} ({filename}:{first_line})  executed {executions}  {verdict}"
    )
}

/// 对外的一份只读快照（报告与测试都从它取数）。
pub struct EntryView {
    /// `jit_token`（分配顺序，报告按它排序）。
    pub token: u32,
    /// `co_qualname`。
    pub name: String,
    /// `co_filename`。
    pub filename: String,
    /// `co_firstlineno`。
    pub first_line: usize,
    /// 通过全部谓词的帧次数。
    pub executions: u64,
    /// 最近一次拦下的原因（`None` ⇒ 可编译）。
    pub obstacle: Option<BlockReason>,
}

impl EntryView {
    /// 报告一行（与 trace 行同源，避免两处各写一份格式）。
    pub fn render(&self) -> String {
        render_line(
            self.token,
            &self.name,
            &self.filename,
            self.first_line,
            self.executions,
            self.obstacle,
        )
    }
}

/// 记一帧：分配／取令牌 → 判形状（一次）→ 判运行态（每次）→ 计数或记原因。
///
/// 只在 `P1` 已通过时被调用（见 [`crate::entry`]）。
pub fn observe(instance: &Instance, code: &CodeObject, frame: &Frame) {
    let Some(token) = token_for(code) else {
        // 令牌空间（2^32-1 个 code object）耗尽 ⇒ 不再记。阶段 2 撞不到；如实少记，不假装。
        return;
    };
    LEDGER.with(|ledger| {
        let mut ledger = ledger.borrow_mut();
        let record = ledger.entry(token).or_insert_with(|| Record::new(code));
        let shape = match record.shape {
            Shape::Unknown => {
                let found = predicate::shape_obstacle(code);
                record.shape = match found {
                    Some(reason) => Shape::Blocked(reason),
                    None => Shape::Clear,
                };
                found
            }
            Shape::Blocked(reason) => Some(reason),
            Shape::Clear => None,
        };
        let obstacle = shape.or_else(|| predicate::frame_obstacle(instance, frame));
        match obstacle {
            // §4.4：不能编译的帧**不计数**（热点只统计真的会去编译的帧）。
            Some(reason) => record.obstacle = Some(reason),
            None => {
                record.executions += 1;
                record.obstacle = None;
            }
        }
        if !record.seen {
            record.seen = true;
            if crate::trace_requested() {
                eprintln!("pyawa-jit: {}", record.render(token));
            }
        }
    });
}

/// 按令牌升序取台账快照（`clear` 之外的唯一读口）。
pub fn entries() -> Vec<EntryView> {
    let mut rows: Vec<(u32, EntryView)> = LEDGER.with(|ledger| {
        ledger
            .borrow()
            .iter()
            .map(|(token, record)| {
                (
                    *token,
                    EntryView {
                        token: *token,
                        name: record.name.clone(),
                        filename: record.filename.clone(),
                        first_line: record.first_line,
                        executions: record.executions,
                        obstacle: record.obstacle,
                    },
                )
            })
            .collect()
    });
    rows.sort_by_key(|(token, _)| *token);
    rows.into_iter().map(|(_, view)| view).collect()
}

/// 清空本线程台账。**测试与 REPL 复用用**：正常进程生命周期里没有调用方。
///
/// **不动令牌计数器**：令牌一旦发出去就不再回收（§4.6 第 1 条：表项按令牌惰性覆盖）。
/// 若连计数器一起清，下次分配就会撞上仍在用的旧令牌、两张 code 合成一行。
pub fn clear() {
    LEDGER.with(|ledger| ledger.borrow_mut().clear());
}

/// 写整张台账：每个 code 一行，末行是合计。
pub fn write_report(out: &mut dyn Write) -> std::io::Result<()> {
    let views = entries();
    writeln!(out, "pyawa-jit（阶段 2：只计数与判定，不生成代码）")?;
    if views.is_empty() {
        writeln!(out, "  没有帧经过接缝")?;
        return Ok(());
    }
    let mut compilable = 0usize;
    let mut blocked = 0usize;
    let mut executions = 0u64;
    for view in &views {
        match view.obstacle {
            None => compilable += 1,
            Some(_) => blocked += 1,
        }
        executions += view.executions;
        writeln!(out, "  {}", view.render())?;
    }
    writeln!(
        out,
        "  合计 {} 个 code object（可编译 {}／被拦 {}），可编译帧共执行 {} 次",
        views.len(),
        compilable,
        blocked,
        executions
    )
}

/// 取这个 code 的令牌；没有就按「进程内单调递增」分配一个（0 永不用作有效令牌）。
///
/// 返回 `None` 只表示令牌空间耗尽（见 [`observe`] 的注释）。
fn token_for(code: &CodeObject) -> Option<u32> {
    let existing = code.jit_token();
    if existing != 0 {
        return Some(existing);
    }
    NEXT_TOKEN.with(|next| {
        let value = next.get().checked_add(1)?;
        next.set(value);
        code.set_jit_token(value);
        Some(value)
    })
}
