// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Emitter {
    /// 复合语句分派：每个语句族一个发射函数（见本文件下方各 `emit_statement_*`）。
    pub(crate) fn emit_statement_compound(&mut self, statement: &Statement, rest: &[Statement]) -> Result<(), CompileError> {
        match statement {
            Statement::Match { .. } => self.emit_statement_match(statement),
            Statement::With { .. } => self.emit_statement_with(statement, rest),
            Statement::Try { .. } => self.emit_statement_try(statement, rest),
            Statement::For { .. } => self.emit_statement_for(statement, rest),
            Statement::While { .. } => self.emit_statement_while(statement, rest),
            Statement::If { .. } => self.emit_statement_if(statement, rest),
            _ => unreachable!("emit_statement_compound 只接收本族的 Statement"),
        }
    }

    /// `Match` 语句的发射（从 `emit_statement_compound` 的臂原样搬来）。
    pub(crate) fn emit_statement_match(&mut self, statement: &Statement) -> Result<(), CompileError> {
        match statement {
            Statement::Match {
                span,
                subject,
                cases,
            } => {
                self.emit_expression(subject)?;
                let end = self.new_label();
                for case in cases {
                    let next_case = self.new_label();
                    let matched = self.new_label();
                    // 模式判定：命中 ⇒ 落到 `matched`；不命中 ⇒ 跳到 `next_case` ✓
                    //（主语**一直留在栈上** ✓ —— 字面量那一档照参照用 `COPY 1` 复制一份再比 ✓）
                    self.emit_pattern_test(&case.pattern, next_case, matched)?;
                    self.mark_label(matched);
                    // **命中之后的次序**（照参照逐条 `dis` 实测）：
                    // ① **捕获先绑** —— `COPY 1; STORE <名字>` ✓（复制一份来绑 ⇒ 守卫看得见这个名字 ✓，
                    //    而且守卫不过时**主语还留在栈上** ✓ ⇒ 下一条 `case` 照常判 ✓）；
                    // ② 再判**守卫**（本层没有 `TO_BOOL` ✓ ⇒ 直接 `POP_JUMP_IF_FALSE` 取真值 ✓，语义相同 ✓）；
                    // ③ 最后把主语 `POP_TOP` 掉 ✓（命中后栈上不留东西 ✓）。
                    match &case.pattern {
                        // 顶层捕获：`COPY 1; STORE 名字`（守卫看得见、主语留在栈上 ✓）
                        Pattern::Capture(name, name_span) => {
                            self.emit_named(*name_span, "COPY", 1);
                            self.emit_store_name(*name_span, name);
                        }
                        // **顶层 `as` 模式**（C1 日常面修 ✗）：`emit_pattern_test` 只测内层、不绑定
                        // （内层成功会跳 `matched` ⇒ 在模式测试里绑会**被跳过** ✗）⇒ 在这里统一绑：
                        // 与 `Capture` 同口径 `COPY 1; STORE 名字` ✓（`case int() as n if n > 10` 于是能看见 n）。
                        Pattern::As(_, name, name_span) => {
                            self.emit_named(*name_span, "COPY", 1);
                            self.emit_store_name(*name_span, name);
                        }
                        _ => {}
                    }
                    if let Some(guard) = &case.guard {
                        self.emit_expression(guard)?;
                        self.emit_jump(*span, opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"), next_case);
                        self.emit_named(*span, "NOT_TAKEN", 0);
                    }
                    self.emit_named(*span, "POP_TOP", 0);
                    self.emit_block(&case.body, false)?;
                    self.emit_jump(*span, opcode::opcode("JUMP_FORWARD").expect("表里有"), end);
                    self.emit_named(*span, "NOT_TAKEN", 0);
                    self.mark_label(next_case);
                }
                // 一条 `case` 都没中 ⇒ 主语还在栈上 ✓ 丢掉 ✓
                self.emit_named(*span, "POP_TOP", 0);
                self.mark_label(end);
                Ok(())
            }
            // **`yield [值]`**（第 124 轮实测）：值 ⇒ `YIELD_VALUE 0` ⇒ `RESUME 5` ⇒ `POP_TOP`；
            //   三条位点全取**整条 `yield`** ✓；收尾也取它 ✓（生成器的收尾块由作用域收口另发 ✓）。
            _ => unreachable!("emit_statement_match 只接收 Statement::Match"),
        }
    }

    /// `With` 语句的发射（从 `emit_statement_compound` 的臂原样搬来）。
    pub(crate) fn emit_statement_with(&mut self, statement: &Statement, rest: &[Statement]) -> Result<(), CompileError> {
        match statement {
            Statement::With {
                items,
                body,
                span,
                is_async,
            } => {
                // **3.14 的 `with` 骨架**（逐条实测，支持多项）：
                //   逐项 `上下文; COPY 1; LOAD_SPECIAL __exit__; SWAP 2; SWAP 3;
                //   LOAD_SPECIAL __enter__; CALL 0; STORE <目标>／POP_TOP`（各项**受保护区**
                //   从自己的 `STORE`／`POP_TOP` 起，嵌套覆盖）
                //   体；**逆序**的退出调用 `LOAD_CONST None×3; CALL 3; POP_TOP`；余部＋收尾
                //   **逆序**的清理块：`PUSH_EXC_INFO; WITH_EXCEPT_START; TO_BOOL; POP_JUMP_IF_TRUE;
                //   NOT_TAKEN; RERAISE 2; <处理过> POP_TOP; POP_EXCEPT; POP_TOP×3`；处理过之后
                //   **内层跳回外层的退出调用**（实测 `JUMP_BACKWARD_NO_INTERRUPT`），最外层接余部＋收尾
                //   末尾 `COPY 3; POP_EXCEPT; RERAISE 1`
                // 异常表：各项受保护区 → 自己的清理块（`depth` ＝ 2×该层项数、`lasti` 打开）；
                //         各清理块 → 末尾（`depth` ＋2）。
                // 退出调用/体内 return 的复制件要按 `async with` 决定是否 await `__aexit__`。
                self.with_async_stack.push(*is_async);
                let context_spans: Vec<Span> =
                    items.iter().map(|(context, _)| context.span()).collect();
                let mut region_starts: Vec<usize> = Vec::with_capacity(items.len());
                for (index, (context, target)) in items.iter().enumerate() {
                    let context_span = context_spans[index];
                    self.emit_expression(context)?;
                    self.emit_at(context_span, opcode::opcode("COPY").expect("COPY 在表里"), 1);
                    self.emit_at(
                        context_span,
                        opcode::opcode("LOAD_SPECIAL").expect("LOAD_SPECIAL 在表里"),
                        // **`async with`**：特殊方法表下标 2／3 是 `__aenter__`／`__aexit__` ✓
                        // （0／1 是 `__enter__`／`__exit__` ✓ —— 表见 `opcode_metadata.rs` ✓）。
                        if *is_async { 3 } else { 1 },
                    );
                    self.emit_at(context_span, opcode::opcode("SWAP").expect("SWAP 在表里"), 2);
                    self.emit_at(context_span, opcode::opcode("SWAP").expect("SWAP 在表里"), 3);
                    self.emit_at(
                        context_span,
                        opcode::opcode("LOAD_SPECIAL").expect("LOAD_SPECIAL 在表里"),
                        if *is_async { 2 } else { 0 },
                    );
                    self.emit_at(context_span, opcode::opcode("CALL").expect("CALL 在表里"), 0);
                    // **`async with` 的进入要等一次**（第 307 轮，照参照实测的形状）：
                    // `GET_AWAITABLE 1; LOAD_CONST None; SEND <出>; YIELD_VALUE 1; RESUME 3;
                    //  JUMP_BACKWARD_NO_INTERRUPT <回>; <出> END_SEND` ✓ —— 与 `async for` 同一套近似 ✓
                    // （`async def` 在本层是生成器 ✓ ⇒ `SEND` 一步就把值拿到 ✓）。
                    if *is_async {
                        // **等待循环的形状**（round 231 与 `await` 同批修正 ✗）：参照 3.14 是
                        // `GET_AWAITABLE 1; LOAD_CONST None; L_send: SEND L_done; YIELD_VALUE 1;
                        // RESUME 3; JUMP_BACKWARD_NO_INTERRUPT L_send; L_done: END_SEND` ✓ ——
                        // **标签在 `SEND` 上**、**中间没有 `POP_TOP`** ✓。先前两处都不对 ✗ ⇒
                        // `async with` 的 `__aenter__`／`__aexit__` 会多让出／栈错位 ✗
                        //（`test_contextlib_async` 的 `AsyncContextManagerTestCase` 一族 ✓）。
                        let await_loop = self.new_label();
                        let await_done = self.new_label();
                        self.emit_at(
                            context_span,
                            opcode::opcode("GET_AWAITABLE").expect("GET_AWAITABLE 在表里"),
                            1,
                        );
                        let none_index = self.intern_constant(Constant::None);
                        self.emit_indexed(context_span, "LOAD_CONST", none_index);
                        self.mark_label(await_loop);
                        self.emit_directed_jump(
                            context_span,
                            opcode::opcode("SEND").expect("SEND 在表里"),
                            await_done,
                            false,
                        );
                        self.emit_at(
                            context_span,
                            opcode::opcode("YIELD_VALUE").expect("YIELD_VALUE 在表里"),
                            1,
                        );
                        self.emit_at(
                            context_span,
                            opcode::opcode("RESUME").expect("RESUME 在表里"),
                            3,
                        );
                        self.emit_directed_jump(
                            context_span,
                            opcode::opcode("JUMP_BACKWARD_NO_INTERRUPT")
                                .expect("JUMP_BACKWARD_NO_INTERRUPT 在表里"),
                            await_loop,
                            true,
                        );
                        self.mark_label(await_done);
                        self.emit_at(
                            context_span,
                            opcode::opcode("END_SEND").expect("END_SEND 在表里"),
                            0,
                        );
                    }
                    region_starts.push(self.unit.code.len());
                    if let Some(target) = target {
                        // **存储走 `for` 目标那条统一入口**（第 405 轮）：名字 ⇒ 按作用域存；
                        // 括号元组 ⇒ `UNPACK_SEQUENCE`（位点＝**组**的跨度 ✓，参照 `dis` 实测）
                        // ＋ 逐名字存 ✓ —— `with … as (a, b)` 直接复用 ✓。
                        self.emit_for_target(target)?;
                    } else {
                        self.emit_at(
                            context_span,
                            opcode::opcode("POP_TOP").expect("POP_TOP 在表里"),
                            0,
                        );
                    }
                }
                // **`with` 体内的 `RETURN_VALUE`**：取最外层 `with` 的**第一项上下文**跨度
                // （实测：嵌套时外层不被内层覆盖；多项时取第一项——退出调用逆序发，最后发它）
                let saved_with_return = self.with_return_span;
                if saved_with_return.is_none() {
                    self.with_return_span = context_spans.first().copied();
                }
                // 体期间记下这一层（`return` 要逐层跑退出调用；内层先 ⇒ 用栈的**逆序**遍历）
                let saved_with_exits = self.with_exit_stack.clone();
                self.with_exit_stack.push(context_spans.clone());
                let saved_epilogue_body = self.in_epilogue_body;
                self.in_epilogue_body = true;
                // **体期间栈上多出 `2 × items.len()` 格**（上下文 ＋ `__exit__`）⇒ 体内嵌套
                // `try`／`with` 的异常表 `depth` 必须算上它们（`record_exception` 读 `with_depth`）。
                // 少了这层记账 ⇒ 体内 `try` 的 `depth` 少 2 ⇒ 抛出时 `dispatch_raise` 把 with 的
                // 两格一起弹掉 ⇒ 退出调用 `CALL 3` 栈空（StackUnderflow）。
                // 记在单独的 `with_depth` 而不是 `handler_depth`：后者还给 `break`／`continue`
                // 数 `POP_EXCEPT` 用，`with` 的格不能算进去（见字段注释）。
                let saved_with_depth = self.with_depth;
                self.with_depth += 2 * items.len();
                // **体内 `return` 的死代码洞**（round 109）：本层收自己的洞 ✓，层外已有的洞继承 ✓。
                let saved_return_holes = core::mem::replace(&mut self.with_return_holes, Vec::new());
                self.emit_block(body, false)?;
                let body_return_holes = core::mem::replace(
                    &mut self.with_return_holes,
                    saved_return_holes,
                );
                self.with_depth = saved_with_depth;
                self.in_epilogue_body = saved_epilogue_body;
                self.with_exit_stack = saved_with_exits;
                self.with_return_span = saved_with_return;
                // **受保护区止于"正常流末尾"** ✓（第 166 轮）：体内有 `return` 时，参照的右端是**退出调用之前**
                // 那一点 ✓（用 `return` 路径记下的 `with_body_end` ✓）；没有 `return` 就仍是当前长度 ✓。
                let body_end = self.unit.code.len();
                let _ = self.with_body_end.take();
                let none_index = self.intern_constant(Constant::None);
                // **`NOP`**（实测，第 256 轮逐案收窄）：只当体里存在**跳向块尾的分支**时才发
                // ——典型是"最后一条是**无 `else` 的 `if`**"（`if flag: return tag` 的假分支就跳到
                // 这条 NOP，再往下才是退出调用）。反例（都不发）：`with cm as y: return y`（体必然终止）、
                // `with a as x, b as y: z = 1`（体直接落下来、没有分支跳过来）
                // ——后者是第 256 轮被**既有用例**当场抓住的过度发射。
                let tail_if = matches!(body.last(), Some(Statement::If { else_body, .. }) if else_body.is_empty());
                if !block_terminates(body) && tail_if {
                    // 位点取体末那条 `if` 的**条件**跨度（实测 `if flag: return tag` 的 `NOP` 是
                    // `(10, 10, 11, 15)`＝`flag` 那段，**不是**"上一条指令"——体里 `return` 的退出
                    // 复制件用的是上下文跨度，用 `last_span` 会落到 `with` 那一行）
                    let nop_span = match body.last() {
                        Some(Statement::If { condition, .. }) => condition.span(),
                        _ => self.last_span,
                    };
                    self.emit_at(nop_span, opcode::opcode("NOP").expect("NOP 在表里"), 0);
                }
                // **单项 `with` 且体必然终止** ⇒ 参照把**正常退出路径整块省掉**（死代码：体里那条
                // `return` 已经跑过退出调用），只留异常路径的清理块（它自带一份退出＋收尾）。
                // 实测 `def f(cm):\n    with cm:\n        return 1\n` 的产物里**没有**第二组
                // `LOAD_CONST×3; CALL 3; POP_TOP`，也没有随之的那对收尾。
                let dead_normal_exit = block_terminates(body) && items.len() == 1;
                // **逆序**的退出调用（内层先退）；每条记一个标签，供清理块跳回
                let mut exit_labels: Vec<usize> = vec![0; items.len()];
                let mut terminated = true;
                // **连续 `with` 的余部重放防爆** ✓（task-32 ✓）：余部里含 `with`／`try` 时，
                // 在最外层清理块重放余部之前打一个标签；清理块正常完成改**跳回**这里（与参照
                // `with a: … with b: …` 的 `JUMP_BACKWARD_NO_INTERRUPT` 同形 ✓）⇒ 代码量线性。
                // 余部不含这两种语句时保持原样（`with … z = 1` 的尾部复制是参照行为 ✓，夹具守着）。
                let needs_continuation = !dead_normal_exit
                    && rest.iter().any(|statement| {
                        matches!(statement, Statement::Try { .. } | Statement::With { .. })
                    });
                let mut continuation: Option<usize> = None;
                if !dead_normal_exit {
                    for index in (0..items.len()).rev() {
                        let context_span = context_spans[index];
                        let label = self.new_label();
                        self.mark_label(label);
                        exit_labels[index] = label;
                        self.emit_with_exit_call(context_span, none_index);
                    }
                    if needs_continuation {
                        let label = self.new_label();
                        self.mark_label(label);
                        continuation = Some(label);
                    }
                    terminated = self.emit_rest_and_tail(rest, *span, None)?;
                }
                // **逆序**的清理块**冷块**（发射计划见 `WithCleanupPlan`）。
                // 本轮是**纯重构**：内容与顺序都不变，只是把"攒计划"与"发射"分开，
                // 好让下一步把发射时机挪到作用域正常路径之后（参照的冷块外提）。
                let plan = WithCleanupPlan {
                    is_async: *is_async,
                    context_spans: context_spans.clone(),
                    region_starts: region_starts.clone(),
                    return_holes: body_return_holes.clone(),
                    body_end,
                    exit_labels: exit_labels.clone(),
                    rest: rest.to_vec(),
                    span: *span,
                    continuation,
                    normal_terminated: terminated,
                };
                // **洞继承**：本层的洞也要让外层切开（外层的保护区同样跨过它们 ✓）。
                self.with_return_holes.extend(body_return_holes);
                terminated &= self.emit_with_cleanups(&plan)?;
                self.epilogue_span = context_spans[0];
                self.epilogue_needed = !terminated;
                self.with_async_stack.pop();
                Ok(())
            }
            _ => unreachable!("emit_statement_with 只接收 Statement::With"),
        }
    }

    /// `Try` 语句的发射（从 `emit_statement_compound` 的臂原样搬来）。
    pub(crate) fn emit_statement_try(&mut self, statement: &Statement, rest: &[Statement]) -> Result<(), CompileError> {
        match statement {
            Statement::Try {
                body,
                handlers,
                else_body,
                finally_body,
                span,
            } => {
                // **体必然终止 ⇒ 正常路径整体不可达**（余部、收尾、以及"在正常路径就地发一遍 finally"
                // 都是死代码）——参照实测：`def f(a): try: return 1 finally: y = 2` 之后接 `z = 3`，
                // 产物里没有 `STORE_FAST z`、常量表也没有 `3`。
                // **正常路径那份 finally**：体只要"终止"（`return`／`raise`／`break`／`continue` 都算）
                // 就走不到它 ⇒ 死代码（`break`／`continue` 的出口各自内联了一份）。
                // 注意与 `unreachable_rest` 的区别：那个还要看**作用域是否落得到底**，只有
                // `return`／`raise` 才算（`break`／`continue` 之后收尾仍要发）。
                let normal_finally_dead = handlers.is_empty()
                    && block_terminates(body)
                    && !block_terminates(finally_body);
                // **块结构模型**（第 229 轮）：照参照实测的布局——
                //   开头 `NOP`（位点 ＝ **整条 `try` 语句**）；套体；套体出口**重放余部＋收尾**
                //   `PUSH_EXC_INFO`（**无位点**的合成指令）；各处理块的类型检查链
                //   （不匹配 → 下一块的检查；最后一块不匹配 → `RERAISE 0`）
                //   每个处理块：体 → `POP_EXCEPT` →（`as 名字` 时清理）→ 重放余部＋收尾
                //   清理块 `COPY 3; POP_EXCEPT; RERAISE 1`（同样无位点）
                self.emit_at(*span, opcode::opcode("NOP").expect("NOP 在表里"), 0);
                let body_start = self.unit.code.len();
                let saved_epilogue_body = self.in_epilogue_body;
                if !finally_body.is_empty() {
                    self.in_epilogue_body = true;
                }
                // 体内的 `return` 要先把 finally 跑一遍（参照实测；见 `finally_stack` 的说明）
                if !finally_body.is_empty() {
                    self.finally_stack.push(finally_body.clone());
                }
                self.try_depth += 1;
                self.emit_block(body, false)?;
                self.try_depth -= 1;
                if !finally_body.is_empty() {
                    self.finally_stack.pop();
                }
                self.in_epilogue_body = saved_epilogue_body;
                let body_end = self.unit.code.len();
                // **`else`**（实测）：紧跟套体（套体正常走完才有它）；它**不在**受保护区内
                //（异常表只盖 `body` ⇒ 所以 `body_end` 要在 else 之前采）
                if !else_body.is_empty() {
                    self.emit_block(else_body, false)?;
                }
                // **`finally`** 的正常路径：就地发一遍（异常路径会经 `PUSH_EXC_INFO` 再发一遍）
                let has_finally = !finally_body.is_empty();
                let finally_label = self.new_label();
                if has_finally {
                    self.mark_label(finally_label);
                // 体必然终止时这一份是**死代码**（`return` 已在 finally 之后返回）⇒ 不发
                    if !normal_finally_dead {
                        self.emit_block(finally_body, false)?;
                    }
                }
                // 套体正常跑完的出口（重放余部＋收尾）——它**不属于**受保护区
                // **纯 `try/finally` 且体必然终止** ⇒ 余部（连同收尾）**不可达**，参照**根本不发**：
                // 实测 `def f(a):\n    try:\n        return 1\n    finally:\n        y = 2\n    z = 3\n`
                // 的产物里既没有 `STORE_FAST z`，常量表也没有 `3`（`co_consts` 只有 `(2,)`）；
                // 体不终止时照旧（`co_consts` = `(1, None)`，即正常路径＋收尾都在）。
                // 只收"没有 `except`"这一支：有处理块时余部可能由处理块**正常完成**而到达。
                let unreachable_rest = handlers.is_empty()
                    && block_returns_or_raises(body)
                    && !block_terminates(finally_body);
                // **连续 `try` 的余部重放防爆** ✓（task-32 ✓）：处理块**正常完成**时若照旧
                // `emit_rest_and_tail(rest)` 重放余部，而余部里又是 `try` ⇒ 每个 try 把"后面所有
                // try"各复制一份（正常出口一份、每个处理块一份）⇒ **指数爆炸**（16 个连续
                // try/except ⇒ 代码 ~2.2 MB ⇒ 跳转实参溢出 ⇒ StackUnderflow／死循环 ✓）。
                // 参照在 `two_tries` 里给的是 `POP_EXCEPT; JUMP_BACKWARD_NO_INTERRUPT → 余部起点`
                //（不复制余部 ✓）⇒ 这里同形：**余部里含 `try`／`with`（会再重放余部的语句）时**，
                // 在正常出口余部前面打个标签，处理块正常完成**跳回去**而不是复制。
                // 不含这两种语句时保持原样（逐字节夹具里 `try … except … z = 3` 的"尾部复制"
                // 就是参照的行为 ⇒ 不能一律改跳 ✓）。
                let needs_continuation = !has_finally
                    && !unreachable_rest
                    && rest.iter().any(|statement| {
                        matches!(statement, Statement::Try { .. } | Statement::With { .. })
                    });
                let mut continuation_label: Option<usize> = None;
                if needs_continuation {
                    let label = self.new_label();
                    self.mark_label(label);
                    continuation_label = Some(label);
                }
                let mut all_terminate = if unreachable_rest {
                    true
                } else if self.block_depth == 1 {
                    self.emit_rest_and_tail(rest, *span, None)?
                } else {
                    // **嵌套** ✓（第 202 轮修 ✗）：只发**余部** ✓、**不发**作用域收尾 ✓，
                    // 但仍要**跳到块尾** ✓（否则处理块会**落进**余部 ✗ ⇒ 实测 `StackUnderflow` ✗），
                    // 并**如实返回"没终止"** ✗ —— 先前返回 `true` ✗ ⇒ 外层（`if` 那一臂）以为整条
                    // `if` 已终止 ⇒ **不再发模块余部** ✗（`print` 就是这样消失的 ✓）。
                    self.emit_block(rest, false)?;
                    if block_terminates(rest) {
                        true
                    } else {
                        if let Some(end) = self.block_end_labels.last().copied() {
                            self.emit_jump(
                                *span,
                                opcode::opcode("JUMP_FORWARD").expect("JUMP_FORWARD 在表里"),
                                end,
                            );
                        }
                        false
                    }
                };
                // **`try/finally`**（没有 `except`）：异常路径＝`PUSH_EXC_INFO`（无位点）＋ finally
                // 再来一遍 ＋ `RERAISE`（粘性位点）＋ 清理三连（实测）
                if handlers.is_empty() {
                    let exception_path = self.unit.code.len();
                    self.emit_named_none("PUSH_EXC_INFO", 0);
                    // **区间起点含 `PUSH_EXC_INFO`** ✓（第 168 轮：与第 ④ 处同款 ✗ —— 照参照 `(10, 4, 14)`
                    //   码元 ✓，区间是 `PUSH_EXC_INFO` 起 ✓）。
                    let finally_region_start = exception_path;
                    self.emit_block(finally_body, false)?;
                    let sticky = self.last_span;
                    self.emit_at(sticky, opcode::opcode("RERAISE").expect("RERAISE 在表里"), 0);
                    let cleanup = self.unit.code.len();
                    // **区间右端＝清理之前（含那条 `RERAISE 0`）** ✓（第 168 轮：参照的右端正是 14 ✓）。
                    let finally_region_end = cleanup;
                    self.emit_named_none("COPY", 3);
                    self.emit_named_none("POP_EXCEPT", 0);
                    self.emit_named_none("RERAISE", 1);
                    self.record_exception(body_start, body_end, exception_path, self.handler_depth, false);
                    self.record_exception(finally_region_start, finally_region_end, cleanup, self.handler_depth + 1, true);
                    self.epilogue_span = *span;
                    self.epilogue_needed = !all_terminate;
                    return Ok(());
                }
                // **处理块入口**＝`PUSH_EXC_INFO` 那条（异常表的 target 就是它；必须采在重放之后）
                // ——它也是**合成指令**：参照给全 `None`（`BC-4` 扩）
                let handler_start = self.unit.code.len();
                // **第一个处理块的区间要包含这条 `PUSH_EXC_INFO`** ✓（第 167 轮：与参照逐字节对齐后
                //   现形 ✓ —— 我们先前从它**之后**起算 ✗，整段晚 1 码元 ✓）。
                let push_exc_offset = self.unit.code.len();
                self.emit_named_none("PUSH_EXC_INFO", 0);
                let mut first_segment_start = Some(push_exc_offset);
                let mut pending_unmatched: Vec<usize> = Vec::new();
                // 最后一个处理块"体后清理"那段的起点（有 `finally` 时异常表第 3 条要用）
                let mut handler_cleanup_start = 0usize;
                for handler in handlers {
                    for skip in pending_unmatched.drain(..) {
                        self.mark_label(skip);
                    }
                    let segment_start = first_segment_start
                        .take()
                        .unwrap_or_else(|| self.unit.code.len());
                    if let Some(exception_type) = &handler.type_ {
                        self.emit_expression(exception_type)?;
                        self.emit_at(
                            handler.span,
                            opcode::opcode("CHECK_EXC_MATCH").expect("CHECK_EXC_MATCH 在表里"),
                            0,
                        );
                        let skip = self.new_label();
                        self.emit_jump(
                            handler.span,
                            opcode::opcode("POP_JUMP_IF_FALSE").expect("POP_JUMP_IF_FALSE 在表里"),
                            skip,
                        );
                        self.emit_at(
                            handler.span,
                            opcode::opcode("NOT_TAKEN").expect("NOT_TAKEN 在表里"),
                            0,
                        );
                        pending_unmatched.push(skip);
                    }
                    // 匹配上了：栈顶是异常实例（有 `as 名字` ⇒ `STORE` 直接吃掉它；否则 `POP_TOP`）
                    if let Some(name) = &handler.name {
                        // **走统一入口** ✓（第 202 轮真 bug 修复 ✗：先前写死 `STORE_NAME` ⇒ 函数里必炸 ✓）。
                        self.emit_store_name(handler.span, name);
                    } else {
                        self.emit_at(
                            handler.span,
                            opcode::opcode("POP_TOP").expect("POP_TOP 在表里"),
                            0,
                        );
                    }
                    // **处理块里的出口**（`return`）同样要先跑 finally。只罩**处理块体**：
                    // 正常路径那份 finally 有自己的位置，不能一起罩（上一轮把 `else` 一起罩住，
                    // 当场弄坏既有语料 `try_else_finally` ✗）。
                    if !finally_body.is_empty() {
                        self.finally_stack.push(finally_body.clone());
                    }
                    // **压一层处理器** ✓（第 203 轮）：里面的 `return` 要按参照收尾 ✓。
                    self.handler_stack.push(handler.name.clone());
                    self.handler_depth += 1;
                    // 处理块出口清理的落点（`break`／`continue` 发射时记进来；见 Emitter 字段注释）。
                    self.handler_exit_cleanups.push(usize::MAX);
                    self.emit_block(&handler.body, false)?;
                    let exit_cleanup_mark = self.handler_exit_cleanups.pop().unwrap_or(usize::MAX);
                    self.handler_depth -= 1;
                    self.handler_stack.pop();
                    if !finally_body.is_empty() {
                        self.finally_stack.pop();
                    }
                    // **处理块体的结束位置**（round 207 真 bug 修 ✗）：处理块段的异常表区间要在这里收尾 ✓ ——
                    // 先前的 `segment_end` 取 `handler_cleanup_start`（＝体后那条 `POP_EXCEPT` **之前**），
                    // 但当体以 `break` 结束时，`break` 会**把余部副本就地发出来**（`POP_EXCEPT` +
                    // 循环后代码，例如 `raise ValueError`）⇒ 那些指令落进了 [处理块起点, handler_cleanup_start)
                    // 区间里 ✗ ⇒ 余部副本里再抛的异常被派发到清理三连（栈只有 `[lasti, exc]` 2 格）
                    // ⇒ `COPY 3` 栈下溢 ✗（`test_collections` 的 `Sequence.index` 就是这条 ✓）。
                    // 参照的区间是 `PUSH_EXC_INFO` 到**体后那条 `POP_EXCEPT` 之前** ✓ ⇒ 这里记体结束位置 ✓。
                    let handler_body_end = self.unit.code.len();
                    // **体以 `break`／`continue`／`return` 结束时**：这些出口会**就地**发一份"余部副本"
                    // （`POP_EXCEPT` ＋ 循环后代码）✓ —— 参照把那份副本放在处理块段**之外**（段止于
                    // 出口那条 `POP_EXCEPT` ✓）⇒ 这里把段尾回退到**最后一条 `POP_EXCEPT`** 的位置 ✓
                    //（否则副本里再抛的异常会落到清理三连、栈少一格 ⇒ `COPY 3` 下溢 ✗）。
                    let handler_body_end = if super::stmt_misc::block_exits_via_jump(&handler.body) {
                        if exit_cleanup_mark != usize::MAX {
                            // **首选**：出口清理那条 `POP_EXCEPT` 的精确偏移（`break`／`continue` 发射时
                            // 记下）——它天然排除掉"就地重放的循环余部副本"（副本里可能有嵌套
                            // `try` 的 `POP_EXCEPT`，旧的回扫法会把副本圈进区间 ⇒ 副本里再抛的
                            // 异常被派发到清理块、少一格栈 ⇒ `StackUnderflow`）。
                            exit_cleanup_mark
                        } else {
                            // 兜底：`return`／`raise` 一类出口没记落点（旧口径原样保留）。
                            let mut cut = handler_body_end;
                            let mut word = handler_body_end / 2;
                            while word > segment_start / 2 {
                                word -= 1;
                                let op = u16::from(self.unit.code[word * 2]);
                                if crate::opcode::opname(op) == Some("POP_EXCEPT") {
                                    cut = word * 2;
                                    break;
                                }
                            }
                            cut
                        }
                    } else {
                        handler_body_end
                    };
                    // **粘性位点**（实测）：体末那条之后的 `POP_EXCEPT`／`as 名字` 清理／收尾都取
                    // **上一条指令**的跨度（`except … as e` 的例子是 `(4,4,4,5)`＝名字 `y` 那段），
                    // 不是处理块语句那段的跨度
                    let sticky = self.last_span;
                    // 有 `finally` 时，"处理块跑完"那段也要兜进 finally 的异常路径（异常表第 3 条）
                    handler_cleanup_start = self.unit.code.len();
                    self.emit_at(
                        sticky,
                        opcode::opcode("POP_EXCEPT").expect("POP_EXCEPT 在表里"),
                        0,
                    );
                    if let Some(name) = &handler.name {
                        let none_index = self.intern_constant(Constant::None);
                        self.emit_indexed(sticky, "LOAD_CONST", none_index);
                        // **两条都走统一入口** ✓（同上 ✗）。
                        self.emit_store_name(sticky, name);
                        self.emit_delete_name(sticky, name);
                    }
                    // **无 `as 名字` 时，区间不含体后的那条 `POP_EXCEPT` 清理** ✓（第 167 轮：逐字节对拍
                    //   后现形 ✓ —— 我们先前把它也圈进去 ✗，长度多 1 码元 ✓）。
                    let segment_end = if handler.name.is_some() {
                        self.unit.code.len()
                    } else {
                        handler_body_end
                    };
                    self.record_handler_segment(
                        segment_start,
                        segment_end,
                        handler.name.is_some(),
                    );
                    if has_finally {
                        // 处理块路径：**跳回正常路径的 finally＋余部＋收尾**（实测
                        // `JUMP_BACKWARD_NO_INTERRUPT`，位点取粘性那条）
                        self.emit_directed_jump(
                            self.last_span,
                            opcode::opcode("JUMP_BACKWARD_NO_INTERRUPT")
                                .expect("JUMP_BACKWARD_NO_INTERRUPT 在表里"),
                            finally_label,
                            true,
                        );
                    } else if let Some(label) = continuation_label {
                        // **处理块正常完成 ⇒ 跳回余部副本起点**（task-32 ✓；与参照
                        // `two_tries` 的 `POP_EXCEPT; JUMP_BACKWARD_NO_INTERRUPT` 同形 ✓）。
                        // 余部只发一份（正常出口那份）⇒ 连续 try 的代码量线性 ✓。
                        self.emit_directed_jump(
                            self.last_span,
                            opcode::opcode("JUMP_BACKWARD_NO_INTERRUPT")
                                .expect("JUMP_BACKWARD_NO_INTERRUPT 在表里"),
                            label,
                            true,
                        );
                        all_terminate &= self.block_depth == 1;
                    } else if self.block_depth == 1 {
                        all_terminate &= self.emit_rest_and_tail(rest, *span, None)?;
                    } else {
                        // **嵌套（`P3-20` 的真 bug ✗，第 353 轮修）**：处理块路径**必须**与套体出口那条
                        // **同一规矩** ✓ —— 只发**余部** ✓、**不发作用域收尾** ✗，然后跳到块尾 ✓。
                        // 先前这里不分深度、一律走 `emit_rest_and_tail` ✗ ⇒ 在**处理块里**发出一条
                        // `LOAD_CONST None; RETURN_VALUE` ✗ ⇒ **模块提前返回** ✓ ⇒ 其后的语句全丢 ✓。
                        // 实测原形（`P3-20` 的最小复现 ✓）：
                        //   try: raise ValueError
                        //   except ValueError:
                        //       print("in handler")
                        //       try: raise TypeError
                        //       except TypeError as exc: b = 2
                        //       print("after nested")
                        //   print("after")          ← 先前这一条跑不到 ✓
                        // 码元证据：处理块里 `print("after nested")` 之后紧跟
                        // `62 LOAD_CONST None; 63 RETURN_VALUE` ✗ ⇒ 正是它 ✓。
                        self.emit_block(rest, false)?;
                        if block_terminates(rest) {
                            all_terminate = true;
                        } else if let Some(end) = self.block_end_labels.last().copied() {
                            self.emit_jump(
                                *span,
                                opcode::opcode("JUMP_FORWARD").expect("JUMP_FORWARD 在表里"),
                                end,
                            );
                        }
                    }
                }
                // **有 `as 名字` 的处理块**：清理区先来一遍"名字清理 ＋ `RERAISE 1`"（实测），
                // 处理块段的异常表目标就指到这里；之后才是"不匹配"的 `RERAISE 0` 与最后的清理块
                let mut name_cleanup = None;
                let named: Vec<String> = handlers
                    .iter()
                    .filter_map(|handler| handler.name.clone())
                    .collect();
                if !named.is_empty() {
                    name_cleanup = Some(self.unit.code.len());
                    for name in named {
                        let none_index = self.intern_constant(Constant::None);
                        // 这一份是**清理块里的合成副本**：参照给全 `None`（`BC-4` 扩）
                        self.emit_indexed_none("LOAD_CONST", none_index);
                        // **按作用域** ✓（第 202 轮真 bug 修复 ✗：先前一律 `STORE_NAME`／`DELETE_NAME`
                        // ⇒ 函数里 `except … as 名字` 的**清理副本**照样会撞"需要命名空间帧" ✓）。
                        if self.global_names.iter().any(|item| item == &name) {
                            let index = self.intern_name(&name);
                            self.emit_indexed_none("STORE_GLOBAL", index);
                            self.emit_indexed_none("DELETE_GLOBAL", index);
                        } else if self.kind == ScopeKind::Function
                            && self.plain_local_slot(&name).is_some()
                        {
                            let slot = self.slot_of(&name);
                            self.emit_indexed_none("STORE_FAST", slot);
                            self.emit_indexed_none("DELETE_FAST", slot);
                        } else {
                            let index = self.intern_name(&name);
                            self.emit_indexed_none("STORE_NAME", index);
                            self.emit_indexed_none("DELETE_NAME", index);
                        }
                    }
                    self.emit_named_none("RERAISE", 1);
                }
                // **最后一个处理块是裸 `except:`** ⇒ 没有"不匹配"这条路 ⇒ 不发 `RERAISE 0`
                // （实测 `try: x = 1 except: y = 2` 的产物里没有它）
                let last_is_bare = handlers.last().is_some_and(|handler| handler.type_.is_none());
                for skip in pending_unmatched.drain(..) {
                    self.mark_label(skip);
                }
                if !last_is_bare {
                    // 不匹配那条 `RERAISE 0` 取**最后一个处理块**那段的跨度（实测 `except … as e`
                    // 的例子是 `(3,4,0,9)`＝`except` 子句），不是整条 `try` 语句的
                    let raise_span = handlers
                        .last()
                        .map(|handler| handler.span)
                        .unwrap_or(*span);
                    self.emit_at(raise_span, opcode::opcode("RERAISE").expect("RERAISE 在表里"), 0);
                }
                let cleanup = self.unit.code.len();
                // 最终清理三连同样是**合成指令**（参照给全 `None`）
                self.emit_named_none("COPY", 3);
                self.emit_named_none("POP_EXCEPT", 0);
                self.emit_named_none("RERAISE", 1);
                self.finish_handler_segments(cleanup, name_cleanup);
                self.record_exception(
                        body_start,
                        body_end,
                        handler_start,
                        self.handler_depth,
                        false,
                    );
                if has_finally {
                    // **`except … finally`**（实测）：处理块链之后再发一遍 `finally` 的异常路径
                    //（`PUSH_EXC_INFO` ＋ finally ＋ `RERAISE` ＋ 清理三连），并把
                    //"处理块跑完那段"兜过去（异常表第 3 条）
                    let finally_path = self.unit.code.len();
                    self.emit_named_none("PUSH_EXC_INFO", 0);
                    let finally_region_start = self.unit.code.len();
                    self.emit_block(finally_body, false)?;
                    let finally_region_end = self.unit.code.len();
                    let sticky = self.last_span;
                    self.emit_at(sticky, opcode::opcode("RERAISE").expect("RERAISE 在表里"), 0);
                    let finally_cleanup = self.unit.code.len();
                    self.emit_named_none("COPY", 3);
                    self.emit_named_none("POP_EXCEPT", 0);
                    self.emit_named_none("RERAISE", 1);
                    self.record_exception(
                        finally_region_start,
                        finally_region_end,
                        finally_cleanup,
                        self.handler_depth + 1,
                        true,
                    );
                    self.record_exception(
                        handler_cleanup_start,
                        finally_path,
                        finally_path,
                        self.handler_depth + 0,
                        false,
                    );
                }
                self.epilogue_span = *span;
                // **每条出口都终止**（复制件各带收尾／余部本身终止）⇒ 作用域落不到末尾 ⇒
                // 不用再补收尾（实测 `try: x = 1 except Exception as e: y = 2` 的产物末尾
                // 没有多余的那对 `LOAD_CONST None; RETURN_VALUE`）
                self.epilogue_needed = !all_terminate;
                Ok(())
            }
            _ => unreachable!("emit_statement_try 只接收 Statement::Try"),
        }
    }

}

