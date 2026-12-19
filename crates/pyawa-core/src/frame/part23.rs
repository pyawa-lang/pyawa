// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
py_object! {
    /// **BC-42** 要求的最小字段集。
    pub struct Frame {
        /// 本帧执行的 code object：**帧持有它的一份引用**（`OM-16`）。
        code: RefCell<Option<NonNull<Header>>>,
        /// **BC-42**／**BC-44**：局部槽数组，长度 = `co_nlocals`。
        locals: UnsafeCell<Vec<Option<NonNull<Header>>>>,
        /// **W3a**／阶段 0：按指令偏移缓存"安全形状"（属性读写 ＋ 下标分派路线；
        /// 见 [`ShapeCacheEntry`] 的分用表）。不改字节码／ABI。
        shape_cache: RefCell<Vec<ShapeCacheEntry>>,
        /// **`LOAD_NAME`／`STORE_NAME` 的落点**：类体／模块帧的"局部变量"是一个**映射**
        /// （`dict`），而不是槽数组——`__build_class__` 把类命名空间交给类体帧。
        namespace: RefCell<Option<NonNull<Header>>>,
        /// **`LOAD_GLOBAL`** 用的全局映射（`BC-57`）：函数帧取函数的 `__globals__`，
        /// 类体帧取定义处那一层，模块体没有单独的一层（此时就是它的命名空间）。
        globals: RefCell<Option<NonNull<Header>>>,
        /// **BC-42**／**BC-43**：值栈，深度上界 = `co_stacksize`（B：`TaggedValue`）。
        stack: UnsafeCell<Vec<TaggedValue>>,
        /// **BC-45** ＋ **localsplus 统一索引**（第 82 轮）：cell 槽数组，**下标是 cell 序号**
        /// （`cellvars` 在前、`freevars` 在后），由 `slot_to_cell` 把**槽号**翻过来。
        /// 也就是说：`locals` 按槽号、`cells` 按 cell 序号 —— 两套编号的桥就是这个映射。
        cells: RefCell<Vec<Option<NonNull<Header>>>>,
        /// **W5-8**：共享的 localsplus 布局（由 code object 持有，帧持 code 引用）。
        layout: core::ptr::NonNull<crate::code::CodeLayout>,
        /// **BC-42**：指令指针，单位是**码元**（`BC-33`：每码元 2 字节）。
        instruction_pointer: Cell<usize>,
        /// **BC-42**：异常表游标（字节偏移，`BC-54`）。
        exception_cursor: Cell<usize>,
        /// **BC-47**：挂起时的恢复点；未挂起为 `None`。
        resume: RefCell<Option<ResumePoint>>,
        /// **恢复时要先抛的异常**（生成器的 `throw`／`close` 用）。
        ///
        /// 参照实现里"抛在挂起点"就是这条路径：恢复前把异常放这儿，`execute` 一恢复就按
        /// **本帧自己的**异常表派发它（所以生成器体里的 `try/except` 能接住它）。
        pending_raise: RefCell<Option<NonNull<Header>>>,
        /// **本地追踪是否启用**（round 181）：`f_trace` 被设成**可调用**值时置位 ✓
        /// （`execute` 主循环每条指令读一次 `Cell<bool>`，未启用时零额外分配 ✓）。
        trace_active: Cell<bool>,
        /// 上次已下发 `'line'` 事件的行号（`-1` ⇒ 还没发过）。
        trace_last_line: Cell<i64>,
        /// 值栈上界（从 code object 抄一份，避免每次入栈都借 `code`）。
        stacksize: usize,
        /// 是否处于挂起状态（`BC-47`）。
        suspended: Cell<bool>,
        /// **`f_back`**（task-43）：调用者帧（**本帧持有一份引用** ✓ —— 捕获的帧在调用者返回后仍能
        /// 沿链读到它 ✓，与参照一致；帧链无环 ⇒ 不会成环）。
        ///
        /// **生命周期**：入帧时由 `CurrentFrameGuard::install` 链上（`set_f_back` **接手一份新引用** ✓），
        /// `frame_clear` 时释放 ✓；`f_back` 属性给出**新引用**或 `None` ✓。
        f_back: RefCell<Option<NonNull<Header>>>,
        /// **`f_generator`**（round 83）：本帧所属的生成器／协程对象（**本帧持有一份引用** ✓；
        /// 普通函数帧为 `None` ✓）。与 `GeneratorObject` 的"持有帧"构成**双向引用** ⇒ 两者
        /// 都走 GC（`traverse`／`clear` 成对 ✓）。
        generator: RefCell<Option<NonNull<Header>>>,
        {
            /// **A-2b**：本帧是否**挂起于 `yield from`**（等价 CPython 的
            /// `FRAME_SUSPENDED_YIELD_FROM`）。只在**普通同步生成器**、且被委托对象是生成器时置位
            /// （`coroutine`／`async_generator` 的 await 循环不置位 ⇒ 它们的 throw/close 路径不动）。
            suspended_yield_from: Cell<bool>,
            /// **A-2b**：挂起于 `yield from` 时，该 `SEND` 的前向目标（`END_SEND` 的码元位置）。
            /// `throw`／`close` 链路由在"内层返回"把父帧送到 `END_SEND` 时用它。
            yield_from_return_target: Cell<usize>,
            /// **A-4 P0**：挂起内核续点（`None` ⇒ 本帧没有挂起的 opcode）。
            ///
            /// **round 339**：`Suspension` 自身 368B（`Option<Suspension>` 无 niche ⇒ 也是 368B），
            /// 内联进 `Frame` 会把每个帧的构造／首触碰放大到 784B —— 递归冷启动的成本几乎全在这。
            /// 改为 `Box`：热帧只带 16B 的 `RefCell<Option<Box<..>>>`，真正挂起时才分配。
            suspension: RefCell<Option<Box<Suspension>>>,
            /// **S2（P0 起按帧）**：本帧"下一次字节码 CALL"的延迟目标（**借用**指针；
            /// `call_from_bytecode` 在调用前置位、返回前清空；只在一步之内有效）。
            deferred_target: Cell<Option<NonNull<Header>>>,
            /// **A-4 P2**：本帧"下一次内层脚本调用"的 CALL 完成模式（见 [`CallCompletion`]）。
            /// 只由 `call_callable` 在类实例化／实例 `__call__` 的**内层调用**前置位，一次性消费。
            call_completion: RefCell<Option<CallCompletion>>,
            /// **A-4 P4b-2**：A-1 `repr` worklist 是否允许在元素脚本 dunder 处挂起（CALL 内一次性）。
            native_plan_armed: Cell<bool>,
        }
    }
}

