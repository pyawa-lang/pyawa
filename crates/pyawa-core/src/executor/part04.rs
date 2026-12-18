// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 读 **cell 槽第 `slot` 格**那个 cell 的值（**新引用**交给调用方）——`LOAD_DEREF` 与本轮新增的
/// `LOAD_FROM_DICT_OR_DEREF` 的兜底路**共用这一处真相**（第 267 轮的诊断在此保留 ✓）。
pub(crate) fn load_deref_value(
    instance: &Instance,
    frame: &Frame,
    code: &CodeObject,
    slot: usize,
) -> Result<NonNull<Header>, ExecError> {
    let cell = match frame.cell(slot) {
        Ok(Some(cell)) => cell,
        Ok(None) => {
            // **诊断升级 ＋ 更接近参照** ✓（第 267 轮）：参照在同样情形给 `NameError` ✓
            // ⇒ 把 **cell 名字**与**作用域**一起报出来 ✓（先前只说"cell 是空的" ✗ ⇒ 无从下手 ✓）。
            let name = localsplus_name(code, slot);
            let message = format!(
                "cannot access free variable '{name}' where it is not associated with a value yet（作用域 {} ✓ 指令 {} ✓）",
                code.name(),
                frame.instruction_pointer()
            );
            return Err(instance.raise_builtin_error("NameError", &message));
        }
        Err(error) => return Err(ExecError::Frame(error)),
    };
    // SAFETY: cell 由帧的 cell 槽持有，存活。
    let object = unsafe { &*cell.as_ptr().cast::<crate::cell::CellObject>() };
    let Some(value) = object.value() else {
        let name = localsplus_name(code, slot);
        let message = format!(
            "cannot access free variable '{name}' where it is not associated with a value yet（作用域 {} ✓ 指令 {} ✓）",
            code.name(),
            frame.instruction_pointer()
        );
        return Err(instance.raise_builtin_error("NameError", &message));
    };
    // SAFETY: 值由 cell 持有，存活。
    unsafe { instance.incref_object(value.as_ptr()) };
    Ok(value)
}

/// **本地追踪的 `'line'` 事件**（round 181）：行号变化时调帧上 `f_trace` 回调
/// （`trace(frame, 'line', None)`；参照的本地追踪只对**设了 `f_trace` 的那一帧**生效 ✓）。
///
/// 递归保护：回调执行期间不再下发事件（`trace_dispatching`），防追踪函数自己被追。
pub(crate) fn trace_line_event<'a>(
    instance: &'a Instance,
    frame: &Owned<'a, Frame>,
    code: &CodeObject,
) -> Result<(), ExecError> {
    let line = line_at_offset(code, frame.get().instruction_pointer()) as i64;
    if line == frame.get().trace_last_line() {
        return Ok(());
    }
    if instance.trace_dispatching() {
        return Ok(());
    }
    // `f_trace` 在**挂载实例字典**里（round 179 的口径 ✓）。
    // SAFETY: frame 由调用方持有，存活。
    // SAFETY: frame 由调用方持有，存活。
    let header = unsafe { frame.as_ptr().cast::<Header>().as_ref() };
    let Some(trace) = header
        .instance_dict()
        .and_then(|dict| instance.dict_get(dict, "f_trace"))
    else {
        return Ok(());
    };
    // **`f_trace_lines=False` 时不发 `'line'` 事件**（round 182）：参照里本地追踪也要过这个开关 ✓。
    if let Some(lines) = header
        .instance_dict()
        .and_then(|dict| instance.dict_get(dict, "f_trace_lines"))
    {
        if instance.truthiness_of(lines).map(|enabled| !enabled).unwrap_or(false) {
            return Ok(());
        }
    }
    // 非可调用值（`test_lineno_with_tracing` 的 `f_trace = True`）⇒ 不发事件 ✓
    // （`trace_active` 只在可调用时置位，这里再守一次，防"设了之后又被换成不可调用值"）。
    if crate::executor::attribute::attribute_lookup_swallowing(instance, trace, "__call__").is_none() {
        return Ok(());
    }
    frame.get().set_trace_last_line(line);
    let frame_value = frame.as_ptr().cast::<Header>();
    let event = instance.new_str("line");
    // 参照的本地追踪回调签名是 `trace(frame, event, arg)` ✓（arg 对 `'line'` 事件是 `None` ✓）。
    let argument = instance.retain(instance.singletons().none());
    instance.set_trace_dispatching(true);
    let result = crate::executor::call::call_callable(
        instance,
        trace,
        None,
        vec![instance.retain(frame_value), event, argument],
        Vec::new(),
        0,
    );
    instance.set_trace_dispatching(false);
    match result {
        Ok(value) => {
            // SAFETY: 返回值是本函数的新引用。
            unsafe { instance.release_object(value.as_ptr()) };
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// 指令**分派组**（round 249 性能，A2-4；`BC-50`：仍**按名字**分派 —— 表用名字建）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpGroup {
    Calls,
    Misc,
    Checks,
    Names,
    Locals,
    Operators,
    Jumps,
    Containers,
    Iterators,
    Match,
    Format,
    Exceptions,
    Imports,
    Attributes,
    Generators,
}

/// 分派组表：名字 → `OpGroup`（唯一真相在 `execute` 的旧 `match name` 语义里，逐条照搬 ✓）。
pub(crate) const DISPATCH_GROUPS: &[(OpGroup, &[&str])] = &[
    (
        OpGroup::Calls,
        &[
            "DICT_MERGE",
            "DICT_UPDATE",
            "CALL_FUNCTION_EX",
            "CALL_INTRINSIC_1",
            "CALL_INTRINSIC_2",
            "LOAD_BUILD_CLASS",
            "LOAD_SPECIAL",
            "PUSH_NULL",
            "MAKE_FUNCTION",
            "SET_FUNCTION_ATTRIBUTE",
            "CALL",
            "CALL_KW",
        ],
    ),
    (
        OpGroup::Misc,
        &[
            "RESUME",
            "NOP",
            "POP_TOP",
            "NOT_TAKEN",
            "LOAD_SMALL_INT",
            "CACHE",
        ],
    ),
    (
        OpGroup::Checks,
        &["CHECK_BOUNDARY_IN", "CHECK_BOUNDARY_OUT", "CHECK_ASSIGNMENT"],
    ),
    (
        OpGroup::Names,
        &[
            "LOAD_COMMON_CONSTANT",
            "LOAD_NAME",
            "LOAD_GLOBAL",
            "STORE_GLOBAL",
            "DELETE_GLOBAL",
            "STORE_NAME",
            "DELETE_NAME",
        ],
    ),
    (
        OpGroup::Locals,
        &[
            "COPY_FREE_VARS",
            "MAKE_CELL",
            "LOAD_LOCALS",
            "STORE_DEREF",
            "DELETE_DEREF",
            "LOAD_DEREF",
            "LOAD_FROM_DICT_OR_DEREF",
            "LOAD_FROM_DICT_OR_GLOBALS",
            "LOAD_CONST",
            "LOAD_FAST",
            "LOAD_FAST_CHECK",
            "LOAD_FAST_BORROW",
            "STORE_FAST",
            "DELETE_FAST",
            "LOAD_FAST_AND_CLEAR",
            "STORE_FAST_LOAD_FAST",
            "LOAD_FAST_LOAD_FAST",
            "LOAD_FAST_BORROW_LOAD_FAST_BORROW",
            "STORE_FAST_STORE_FAST",
        ],
    ),
    (
        OpGroup::Operators,
        &[
            "TO_BOOL",
            "UNARY_NOT",
            "UNARY_NEGATIVE",
            "UNARY_INVERT",
            "CONTAINS_OP",
            "IS_OP",
            "COMPARE_OP",
            "BINARY_OP",
        ],
    ),
    (
        OpGroup::Jumps,
        &[
            "JUMP_FORWARD",
            "JUMP_BACKWARD",
            "JUMP_BACKWARD_NO_INTERRUPT",
            "POP_JUMP_IF_TRUE",
            "POP_JUMP_IF_FALSE",
            "POP_JUMP_IF_NONE",
            "POP_JUMP_IF_NOT_NONE",
        ],
    ),
    (
        OpGroup::Containers,
        &[
            "BUILD_TUPLE",
            "BUILD_LIST",
            "BUILD_SET",
            "BUILD_SLICE",
            "BINARY_SLICE",
            "BUILD_MAP",
            "BUILD_STRING",
            "UNPACK_SEQUENCE",
            "UNPACK_EX",
            "LIST_APPEND",
            "SET_ADD",
            "MAP_ADD",
            "LIST_EXTEND",
            "SET_UPDATE",
            "GET_LEN",
            "STORE_SUBSCR",
            "STORE_SLICE",
            "DELETE_SUBSCR",
        ],
    ),
    (
        OpGroup::Iterators,
        &[
            "GET_ITER",
            "FOR_ITER",
            "END_FOR",
            "POP_ITER",
            "GET_YIELD_FROM_ITER",
            "GET_AITER",
            "GET_ANEXT",
            "END_ASYNC_FOR",
            "CLEANUP_THROW",
            "GET_AWAITABLE",
            "SEND",
            "END_SEND",
        ],
    ),
    (
        OpGroup::Match,
        &["MATCH_SEQUENCE", "MATCH_MAPPING", "MATCH_KEYS", "MATCH_CLASS"],
    ),
    (
        OpGroup::Format,
        &[
            "FORMAT_SIMPLE",
            "CONVERT_VALUE",
            "FORMAT_WITH_SPEC",
            "SWAP",
            "COPY",
        ],
    ),
    (
        OpGroup::Exceptions,
        &[
            "PUSH_EXC_INFO",
            "POP_EXCEPT",
            "CHECK_EXC_MATCH",
            "RERAISE",
            "WITH_EXCEPT_START",
            "RAISE_VARARGS",
        ],
    ),
    (
        OpGroup::Imports,
        &["IMPORT_NAME", "IMPORT_FROM"],
    ),
    (
        OpGroup::Attributes,
        &["LOAD_ATTR", "STORE_ATTR", "DELETE_ATTR"],
    ),
    (
        OpGroup::Generators,
        &["RETURN_VALUE", "YIELD_VALUE", "RETURN_GENERATOR"],
    ),
];

/// 编号 → `(分派组, 名字)` 表（round 249 性能，A2-4）。
///
/// 表在**首次执行**时由 `DISPATCH_GROUPS` × `opcode::opcode(名字)` 建（名字是唯一真相 ⇒
/// 仍满足 `BC-50` 的"一律按名字分派、不依赖具体编号"✓）。`run_frame` 在循环外取一次表引用，
/// 每条指令只剩一次数组下标 ⇒ 不再 `opcode::opname()` ＋ 对 ~200 个字符串做 match ✗。
pub(crate) fn instruction_terms() -> &'static [Option<(OpGroup, &'static str)>; 256] {
    static TERMS: std::sync::OnceLock<[Option<(OpGroup, &'static str)>; 256]> =
        std::sync::OnceLock::new();
    TERMS.get_or_init(|| {
        let mut table: [Option<(OpGroup, &'static str)>; 256] = [None; 256];
        for (group, names) in DISPATCH_GROUPS {
            for name in *names {
                if let Some(number) = crate::opcode::opcode(name) {
                    if let Some(slot) = table.get_mut(number as usize) {
                        *slot = Some((*group, name));
                    }
                }
            }
        }
        table
    })
}


/// **显式帧栈的"一帧全部运行时状态"**（`PLAN §12.22` S2 的第一步）。
///
/// 把原先 `execute` 里的"装守卫 → 解码 → 跑循环"拆成可复用的一份：单帧运行仍与旧实现
/// **逐条等价**（守卫顺序／异常派发／生成器挂起都在同一位置），但状态现在能放进栈里——
/// 下一阶段"压帧＋回主循环"（脚本调用不吃原生栈）就以此为底座。
/// **A-2a**：`SEND` 命中生成器时压进来的**委托帧**记账。
///
/// 委托帧与脚本调用帧共用同一个 [`FrameSlot`]／`execute_stack`：让出值回填父帧继续父帧的
/// `YIELD_VALUE`、返回时回填并跳 `END_SEND`、异常按 `SEND` 偏移走父帧异常表；**每帧不新开
/// 原生 `execute`**（因此不吃 D1；深度计 `recursion_limit`）。
/// **A-4 P3c**：委托帧的**完成语义**。
#[derive(Clone, Copy)]
pub(crate) enum DelegateMode {
    /// `yield from`（A-2a）：让出 ⇒ 父帧继续；返回 ⇒ 返回值压父帧并跳 `END_SEND`。
    Send { return_target: usize },
    /// `FOR_ITER` 命中生成器：让出 ⇒ 值压父帧、父帧继续；返回 ⇒ 压 NULL 占位并跳耗尽目标。
    ForIter { jump_target: usize },
    /// `next(gen)`：让出 ⇒ 值即 CALL 结果；返回 ⇒ `StopIteration(返回值)`（带 default 时压默认值）。
    Next,
}

pub(crate) struct DelegateSlot {
    /// 被委托的生成器（本槽持有一份引用：出栈时清 `running`、按需标 `finished` 并归还）。
    pub(crate) generator: NonNull<Header>,
    /// 完成语义（`Send`／`ForIter`／`Next`）。
    pub(crate) mode: DelegateMode,
}

/// 显式帧栈：进入子帧时接管当前函数对象，出帧时恢复。
pub(crate) struct CurrentFunctionGuard<'a> {
    pub(crate) instance: &'a Instance,
    pub(crate) previous: Option<NonNull<Header>>,
}

impl Drop for CurrentFunctionGuard<'_> {
    fn drop(&mut self) {
        self.instance.set_current_function(self.previous);
    }
}

pub(crate) struct FrameSlot<'a> {
    /// 本帧的全局映射守卫（`globals()`；`Drop` 恢复调用者那份）。同 globals 时省略（B Phase2）。
    pub(crate) _globals_guard: Option<CurrentGlobalsGuard<'a>>,
    /// 当前帧守卫（`sys._getframe()`；`Drop` 恢复）。轻量槽只改 `current_frame`、不链 `f_back`／不 `push_frame`。
    pub(crate) _frame_guard: FrameChainGuard<'a>,
    /// 异常状态守卫（`Drop` 截回入口深度）。
    pub(crate) _exception_guard: ExceptionStateGuard<'a>,
    /// 帧自身（本槽持有一份引用）。
    pub(crate) frame: Owned<'a, Frame>,
    /// 本帧的解码器（位置跨"让出／恢复"保留）。
    ///
    /// **SAFETY 依据**：`Decoder` 借用的 `co_code` 字节由 `frame` 持有的 code object 保活
    /// （`BC-42`），而 `FrameSlot` 的存活期不超过 `frame` 的引用期 ⇒ 借用合法。
    pub(crate) decoder: Decoder<'a>,
    /// 恢复点上的"待抛异常"（`throw`／`close`）。
    pub(crate) forced_raise: Option<NonNull<Header>>,
    /// 本帧**最近一条指令的字节偏移**（S2 的 CALL 展开要在调用者这一偏移上派发异常）。
    pub(crate) call_offset: usize,
    /// **A-2a**：`Some` ⇒ 本槽是 `SEND` 内联的**生成器委托帧**（不是脚本调用帧）。
    pub(crate) delegate: Option<DelegateSlot>,
    /// **A-4 P0**：`true` ⇒ 本槽是某条 opcode 的**挂起子调用帧**（返回值要进父帧续点 `memo`，
    /// 不能像 S2 那样直接压父帧值栈）。
    pub(crate) resume_op: bool,
    /// **A-4 P2**：`Some` ⇒ 本槽是"类实例化 `__init__`"的完成帧：子帧返回值必须是 `None`，
    /// CALL 的结果是这个已建好的实例（本槽持有它那一份引用）。
    pub(crate) override_result: Option<NonNull<Header>>,
    /// **A-4 P3**：`Some` ⇒ 本槽是 `next(obj, default)` 的 `__next__` 帧：`StopIteration` 由本槽
    /// 吞掉并压这个默认值（本槽持有它那一份引用）。
    pub(crate) next_default: Option<NonNull<Header>>,
    /// **A-4 P4**：`Some(protocol)` ⇒ 本槽是 `repr`／`str` 的文本 dunder 帧：返回值必须是 `str`。
    pub(crate) text_label: Option<crate::frame::TextProtocol>,
    /// **A-4 P4b-2**：本槽是 A-1 worklist 的元素 `__repr__` 子帧（返回后续跑 worklist）。
    pub(crate) native_child: bool,
    /// 本槽执行期间的当前函数（deferred frame）。
    pub(crate) function_guard: Option<CurrentFunctionGuard<'a>>,
}

impl<'a> FrameSlot<'a> {
    pub(crate) fn  new(instance: &'a Instance, frame: Owned<'a, Frame>) -> Result<Self, ExecError> {
        Self::new_with_chain(instance, frame, /* light */ true)
    }

    /// 建执行槽；`light` 时省 `f_back`／`push_frame`（B Phase2 真轻量路径，非 round 329 假轻量）。
    pub(crate) fn  new_with_chain(
        instance: &'a Instance,
        frame: Owned<'a, Frame>,
        light: bool,
    ) -> Result<Self, ExecError> {
        let code_header = frame.get().code().expect("BC-42：帧必须持有 code object");
        // SAFETY: 帧持有一份对 code object 的引用（BC-42），且本槽的 `frame` 字段活到槽结束。
        let code: &'a CodeObject = unsafe { &*code_header.as_ptr().cast::<CodeObject>() };
        // **BC-47**：挂起的帧（生成器／await）从**恢复点**接着跑。
        if frame.get().is_suspended() {
            frame.get().resume()?;
        }
        let forced_raise = frame.get().take_pending_raise();
        let globals = frame.get().globals().or_else(|| frame.get().namespace());
        let globals_guard = if globals == instance.current_globals() {
            None
        } else {
            Some(CurrentGlobalsGuard::install(instance, globals))
        };
        let frame_header: NonNull<Header> = frame.as_ptr().cast::<Header>();
        // 生成器／追踪／已挂起 ⇒ 必须全量帧链；其余普通脚本 CALL 走轻量。
        let use_light = light
            && !frame.get().trace_active()
            && frame.get().generator().is_none()
            && !frame.get().is_suspended()
            && instance.global_trace_is_none()
            && instance.global_profile_is_none();
        let frame_guard = if use_light {
            FrameChainGuard::light(instance, Some(frame_header))
        } else {
            FrameChainGuard::full(instance, Some(frame_header))
        };
        let exception_guard = ExceptionStateGuard::install(instance);
        let mut decoder = Decoder::new(code.code());
        decoder.set_position(frame.get().instruction_pointer());
        Ok(Self {
            _globals_guard: globals_guard,
            _frame_guard: frame_guard,
            _exception_guard: exception_guard,
            frame,
            decoder,
            forced_raise,
            call_offset: 0,
            delegate: None,
            resume_op: false,
            override_result: None,
            next_default: None,
            text_label: None,
            native_child: false,
            function_guard: None,
        })
    }

    /// **A-2a**：建一个**委托帧**。`generator`／`sent` 的**新引用**由本函数接手
    /// （任何失败路径都归还，不在半途泄引用）。
    pub(crate) fn  new_delegate(
        instance: &'a Instance,
        frame: Owned<'a, Frame>,
        generator: NonNull<Header>,
        sent: NonNull<Header>,
        mode: DelegateMode,
    ) -> Result<Self, ExecError> {
        let mut slot = match Self::new_with_chain(instance, frame, /* light */ false) {
            Ok(slot) => slot,
            Err(error) => {
                // SAFETY: 两个都是调用方交来的新引用，本函数未接手成功 ⇒ 归还。
                unsafe {
                    instance.release_object(sent.as_ptr());
                    instance.release_object(generator.as_ptr());
                }
                return Err(error);
            }
        };
        // "送进去的值"交给内层帧值栈（`Frame::push` 接手**新引用**；失败时引用还在我们手里）。
        if let Err(error) = slot.frame.get().push(sent) {
            // SAFETY: push 失败没有接手 sent；generator 也尚未交给任何地方。
            unsafe {
                instance.release_object(sent.as_ptr());
                instance.release_object(generator.as_ptr());
            }
            return Err(error.into());
        }
        slot.delegate = Some(DelegateSlot { generator, mode });
        Ok(slot)
    }

    /// **A-2a**：收掉委托帧的生成器记账（出栈时调用）。
    ///
    /// * `finished`：内层**返回／异常**（生成器就此作废）⇒ 置 `finished`；
    ///   让出（yield）则只清 `running`、生成器保持挂起。
    /// * 同时归还本槽持有的那份生成器引用。
    pub(crate) fn  finish_delegate(&mut self, instance: &Instance, finished: bool) {
        let Some(delegate) = self.delegate.take() else {
            return;
        };
        // SAFETY: 本槽持有一份引用，生成器存活。
        let object = unsafe { &*delegate.generator.as_ptr().cast::<GeneratorObject>() };
        object.set_running(false);
        if finished {
            object.mark_finished();
        }
        // SAFETY: 归还本槽那一份引用。
        unsafe { instance.release_object(delegate.generator.as_ptr()) };
    }
}

/// 单帧跑一次"直到返回／让出／异常"（异常直接以 `Err(Raised)` 交回调用者）。
pub(crate) enum FrameEvent<'a> {
    Return(Value<'a>),
    Yield(NonNull<Header>),
}

/// **W5-1**：取下一条指令。命中预解码表就跳过字节解码；缺项/异常回落 `Decoder`。
#[inline]
pub(crate) fn fetch_instruction(
    decoded: Option<&[Option<Instruction>]>,
    decoder: &mut Decoder,
) -> Result<Option<Instruction>, DecodeError> {
    if let Some(decoded) = decoded {
        let position = decoder.position();
        if let Some(instruction) = decoded.get(position).copied().flatten() {
            decoder.set_position(instruction.offset + instruction.size);
            return Ok(Some(instruction));
        }
    }
    decoder.next_instruction()
}

pub(crate) fn run_frame<'a>(
    instance: &'a Instance,
    slot: &mut FrameSlot<'a>,
) -> Result<FrameEvent<'a>, ExecError> {
    let code_header = slot.frame.get().code().expect("BC-42：帧必须持有 code object");
    // SAFETY: 帧存活，code object 由其持有。
    let code: &'a CodeObject = unsafe { &*code_header.as_ptr().cast::<CodeObject>() };
    let frame = &slot.frame;
    // **ADR-006／`DESIGN-JIT` §4.3**：JIT 接缝**只在帧起点**问一次（`ip == 0` 且未挂起）。
    // 关态（默认）这里只多一次 `Cell::get()`（`G9` 的 off-path 成本）；`Compiled` 的返回值
    // 与解释器自己跑完 `RETURN_VALUE` 走**同一条**收编路径（下面的 `FrameEvent::Return` 消费方）。
    if let Some(entry) = instance.jit_entry() {
        let current = frame.get();
        if !code.jit_skip() && current.instruction_pointer() == 0 && !current.is_suspended() {
            match entry(instance, code, current) {
                crate::JitOutcome::Compiled(value) => return Ok(FrameEvent::Return(value)),
                // 异常已由 JIT 的调用 helper 保活 ⇒ 直接交给上层，**不再回落重跑**。
                crate::JitOutcome::Raised(error) => return Err(error),
                crate::JitOutcome::Fallback => {}
            }
        }
    }
    crate::executor::quickening::ensure(instance, code);
    // **W4b-1**：计划建好后不可变；无融合的 code 完全跳过 `try_execute`。
    let quick_plan = code.quick_plan_ptr();
    let quick_active = quick_plan.filter(|plan| unsafe { &**plan }.has_any);
    let quick_blocks = quick_plan.filter(|plan| unsafe { &**plan }.has_blocks);
    // **W5-1**：计划里同时带一份按码元偏移预解码的指令表；`co_code`/`dis` 不变。
    // SAFETY: 计划装好后不再变更（`decoded` 只读）。
    let decoded_plan = quick_plan.map(|plan| unsafe { &(*plan).decoded });
    let slot_trace = slot_trace_enabled();
    // **每实例内存配额**（`OM-3` 扩，沙箱硬需求）：配额为 0（默认宿主）时只多读一次 `Cell`
    // （在循环外读一次本地量 ⇒ 每条指令只剩一个分支 ✓）；命中位由分配器置、这里**取走**并抛
    // 可捕获的 `MemoryError`（不 abort ✗）。处理块／`finally` 照常能跑 ✓。
    let memory_limit = instance.memory_limit();
    // 分派表在循环外取一次（`OnceLock` 原子读不再落到每条指令上）。
    let terms = instruction_terms();
    loop {
        let Some(instruction) = fetch_instruction(decoded_plan.map(|v| &**v), &mut slot.decoder)? else {
            break;
        };
        // **`throw`／`close` 的待抛异常**（恢复点上有就按本帧异常表派发 ✓；先前被本轮配额
        // 改动误删，此处恢复 ✓）。
        if let Some(exception) = slot.forced_raise.take() {
            // `take_pending_raise` 交回的是**一份裸引用**（帧的待抛槽）⇒ 交给 RAII 守卫接管。
            dispatch_raise(
                instance,
                frame.get(),
                code.exceptiontable(),
                frame.get().instruction_pointer() * 2,
                crate::raise_guard::RaiseRef::from_owned(instance, exception),
                &mut slot.decoder,
            )?;
            continue;
        }
        if memory_limit != 0 {
            // **按参照语义派发**（可捕获 ✓）：走异常表（与普通运行时异常同一路径），不能直接
            // `return Err`（那会越过 Python 层 `except` ✗）。抛错时会抬高水位一档 slack，让处理块
            // 能继续分配／清理（见 `Instance::memory_budget_error` ✓）。
            match instance.enforce_memory_quota() {
                Ok(()) => {}
                Err(ExecError::Raised { exception }) => {
                    dispatch_raise(
                        instance,
                        frame.get(),
                        code.exceptiontable(),
                        instruction.offset * 2,
                        exception,
                        &mut slot.decoder,
                    )?;
                    continue;
                }
                Err(other) => return Err(other),
            }
        }
        // **`AB-5`①**：宿主请求中断后就地停手（每条指令查一次，按实例存，`CX-3`）。
        if instance.interrupted() {
            return Err(ExecError::Interrupted);
        }
        let opcode_number = instruction.opcode;
        frame.get().set_instruction_pointer(instruction.offset);
        if let Some(plan) = quick_active {
            // SAFETY: 计划装好后不再变更（条目只读，hit 为 Cell）。
            let plan = unsafe { &*plan };
            if quick_blocks.is_some()
                && crate::executor::quickening::try_block(
                    instance,
                    frame.get(),
                    code,
                    plan,
                    instruction.offset,
                    &mut slot.decoder,
                )?
            {
                continue;
            }
            if crate::executor::quickening::try_execute(
                instance,
                frame.get(),
                code,
                plan,
                instruction.offset,
                &mut slot.decoder,
            )? {
                continue;
            }
        }
        slot.call_offset = instruction.offset;
        // **本地追踪的 `'line'` 事件**（round 181）：只有 `f_trace` 被设成可调用值时
        // `trace_active` 才为真 ⇒ 未启用时只多读一个 `Cell<bool>` ✓（实测开销在噪声内）。
        if frame.get().trace_active() {
            trace_line_event(instance, frame, code)?;
        }
        let oparg = instruction.oparg as usize;

        // **BC-50：仍按名字分派，禁止依赖具体编号** —— 但每条指令只做一次**静态表查**：
        // 编号 → (分派组, 名字)（表由名字建 ✓）；不再 `opname()` ＋ 对 ~200 个名字做字符串 match ✗
        //（round 249 性能，A2-4）。
        let Some((group, name)) = terms[opcode_number as usize] else {
            return Err(ExecError::NotImplemented { opcode: opcode_number });
        };

        // 把"一条指令"的执行包进闭包：这样异常能被这里接住并派发到处理块（BC-60 ①）。
        // 闭包返回 `Option<Value>`：`Some` 表示这条指令结束了整个执行（`RETURN_VALUE`）。
        let outcome = (|| -> Result<Step<'a>, ExecError> {
        match group {
            OpGroup::Calls => return step_calls::step_calls(instance, frame, oparg, opcode_number, name),
            OpGroup::Misc => return step_misc::step_misc(instance, frame, oparg, name),
            OpGroup::Checks => return step_checks::step_checks(instance, frame, oparg, opcode_number, name),
            OpGroup::Names => return step_names::step_names(instance, frame, code, oparg, opcode_number, name),
            OpGroup::Locals => return step_locals::step_locals(instance, frame, code, oparg, opcode_number, name, slot_trace),
            OpGroup::Operators => return step_operators::step_operators(instance, frame, oparg, opcode_number, name),
            OpGroup::Jumps => return step_jumps::step_jumps(instance, frame, &mut slot.decoder, &instruction, opcode_number, name),
            OpGroup::Containers => return step_containers::step_containers(instance, frame, code, oparg, opcode_number, name),
            OpGroup::Iterators => return step_iterators::step_iterators(instance, frame, &mut slot.decoder, &instruction, opcode_number, name),
            OpGroup::Match => return step_match::step_match(instance, frame, oparg, opcode_number, name),
            OpGroup::Format => return step_format::step_format(instance, frame, oparg, opcode_number, name),
            OpGroup::Exceptions => return step_exceptions::step_exceptions(instance, frame, oparg, opcode_number, name),
            OpGroup::Imports => return step_imports::step_imports(instance, frame, code, oparg, opcode_number, name),
            OpGroup::Attributes => return step_attributes::step_attributes(instance, frame, code, oparg, opcode_number, name),
            OpGroup::Generators => return step_generators::step_generators(instance, frame, code, &instruction, name),
        }
        })();

        match outcome {
            Ok(Step::Return(value)) => return Ok(FrameEvent::Return(value)),
            Ok(Step::Yield(value)) => {
                // **生成器挂起 ⇒ 断开 `f_back`**（round 119 真 leak 修）：参照里挂起期间
                // `gi_frame.f_back is None` ✓；本层先前保留 f_back 的**强引用** ⇒ 生成器帧把
                // "创建它的调用者帧"钉住 ⇒ `帧 → 类 → 类型字典 → __del__ 闭包 cell → 生成器 → 帧`
                // 成环，且类的 rc 永远多 1（实测 `class A(UserList)` 的 A `rc=2`、referrer 正是
                // `frame(wrapper)`）⇒ `test_userlist.test_free_after_iterating` 收不掉 ✗。
                if let Some(parent) = frame.get().take_f_back() {
                    // SAFETY: f_back 那份由本帧持有，这里交还。
                    unsafe { instance.release_object(parent.as_ptr()) };
                }
                return Ok(FrameEvent::Yield(value));
            }
            Ok(Step::Continue) => {}
            Err(ExecError::Raised { exception }) => {
                // BC-60 ①：按异常表回退值栈到 `depth`、按 `lasti` 压最后一条指令偏移、
                // 压异常实例、跳到处理块入口（实测：入口就是 `PUSH_EXC_INFO` 那条指令）。
                // **显式帧栈（S2）**：本帧处理不了 ⇒ 原样把异常交回驱动（由它弹帧并在调用者
                // 的 `CALL` 偏移上重新派发；与递归版的 `Err(Raised)` 上抛同义）。
                dispatch_raise(
                    instance,
                    frame.get(),
                    code.exceptiontable(),
                    instruction.offset * 2,
                    exception,
                    &mut slot.decoder,
                )?;
            }
            Err(other) => {
                // **帧错误现场**（round 205 诊断）：`PYAWA_FRAME_ERR_DEBUG=1` 时打当前帧
                // （code 名／指令偏移／栈深）与 `f_back` 链，用来定位"哪条字节码把栈弹空" ✓。
                {
                    static FRAME_ERR_DEBUG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
                    if crate::diag::flag_cached("PYAWA_FRAME_ERR_DEBUG", &FRAME_ERR_DEBUG) {
                        if matches!(other, ExecError::Frame(_)) {
                            let mut names: Vec<String> = Vec::new();
                            names.push(format!(
                                "{}@{} stack={}",
                                code.name(),
                                frame.get().instruction_pointer(),
                                frame.get().depth()
                            ));
                            let mut cursor = frame.get().f_back();
                            while let Some(parent) = cursor {
                                // SAFETY: f_back 链上的帧由各自持有者保活。
                                let parent_frame = unsafe { &*parent.as_ptr().cast::<Frame>() };
                                let name = parent_frame
                                    .code()
                                    .map(|code| unsafe {
                                        &*code.as_ptr().cast::<crate::code::CodeObject>()
                                    })
                                    .map(|code| code.name().to_owned())
                                    .unwrap_or_default();
                                names.push(format!(
                                    "{name}@{}",
                                    parent_frame.instruction_pointer()
                                ));
                                cursor = parent_frame.f_back();
                            }
                            eprintln!("[frame-err] {other:?} 链={names:?}");
                        }
                    }
                }
                return Err(other);
            }
        }
    }
    Err(ExecError::FellOffEnd)
}

pub fn execute<'a>(
    instance: &'a Instance,
    frame: &Owned<'a, Frame>,
) -> Result<ExecOutcome<'a>, ExecError> {
    // **原生递归守卫**（`PLAN §12.22` S2）：嵌套的 `execute` 只来自"原生（内建回调）→ 脚本"
    // 这条链；脚本→脚本调用走下面的**显式帧栈**（不吃原生栈）⇒ 这里防的是回调递归把栈顶穿。
    if !instance.enter_native_execute() {
        return Err(instance.raise_builtin_error(
            "RecursionError",
            "maximum recursion depth exceeded",
        ));
    }
    let result = execute_stack(instance, frame);
    instance.leave_native_execute();
    result
}

/// **JIT 帧 runner 接缝**（第二层/自调用）：调用方已完成参数绑定与帧创建，
/// 这里安装当前帧并交给 JIT 入口；`Fallback` 返回 `Ok(None)`，由调用方再走解释器。
///
/// 不负责 native 深度记账（那是 `execute` 的职责）；调用方必须已经做完递归深度守卫。
/// 这是把 `call_callable` 的函数执行尾段抽成 runner 的核心接口，后续 native self-call 使用。
pub fn execute_with_jit_runner<'a>(
    instance: &'a Instance,
    frame: &Owned<'a, Frame>,
    runner: crate::JitEntryFn,
) -> Result<Option<crate::Value<'a>>, ExecError> {
    let Some(code_header) = frame.get().code() else {
        return Ok(None);
    };
    // SAFETY: 帧持有 code object 的引用，存活到本次调用返回。
    let code = unsafe { &*code_header.as_ptr().cast::<crate::CodeObject>() };
    // 直接自调用走轻量帧链（与 execute_stack 的普通脚本帧一致），仍接 f_back/current_frame。
    let guard = FrameChainGuard::light(instance, Some(frame.as_ptr().cast::<crate::Header>()));
    let outcome = runner(instance, code, frame.get());
    drop(guard);
    match outcome {
        crate::JitOutcome::Compiled(value) => Ok(Some(value)),
        crate::JitOutcome::Raised(error) => Err(error),
        crate::JitOutcome::Fallback => Ok(None),
    }
}

