// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Emitter {
    /// `For` 语句的发射（从 `emit_statement_compound` 的臂原样搬来）。
    pub(crate) fn emit_statement_for(&mut self, statement: &Statement, rest: &[Statement]) -> Result<(), CompileError> {
        match statement {
            Statement::For {
                span: for_span,
                target,
                target_span,
                tuple_targets,
                iterable,
                body,
                else_body,
                is_async,
            } => {

                // **`.0` 两处特例**（第 139／140 轮实测）：生成器表达式体的 `for … in .0` ✓
                //   ① **不发 `GET_ITER`** ✗（`.0` 本身就是迭代器 ✓，普通 `for` 才要 ✓）；
                //   ② 参照对它的读取是 **`LOAD_FAST`**（非 borrow ✗）。
                let loop_label = self.new_label();
                let exhausted = self.new_label();
                if *is_async {
                    // **`async for`**（第 306 轮）：照参照 `dis` 实测的骨架 ——
                    // `<可迭代>; GET_AITER; [循环] GET_ANEXT; LOAD_CONST None; SEND <出>; YIELD_VALUE 1;
                    //  RESUME 3; JUMP_BACKWARD_NO_INTERRUPT <循环>; <出> END_SEND; NOT_TAKEN`，
                    // 之后的目标绑定／体／回跳**与普通 `for` 走同一条路** ✓（回跳落在 `GET_ANEXT` 上 ✓）。
                    // **两条如实登记的偏差**：① 参照把 `CLEANUP_THROW`／`END_ASYNC_FOR` 接在一条**异常表**
                    // 条目上（耗尽路径 ✓）——本层**没有**发那条条目 ⇒ 异步迭代器耗尽时异常会上抛；
                    // ② `async def` 在本层本就是**生成器近似**。⇒ 这一格先求"**能编译、能 import**"
                    // （上限诊断里 `asyncio`／`contextlib` 两族共 **53** 个模块压在它上面）。
                    self.emit_expression(iterable)?;
                    // **`.0` 已是 async iterator**（异步生成器表达式体内 ✓）：外层已做 `GET_AITER` ⇒
                    // 这里不再做（与普通 `for` 的 `.0` 特例同口径 ✓）。
                    let zero_already_aiter =
                        matches!(iterable, Expression::Name(name, _) if name == ".0");
                    if !zero_already_aiter {
                        self.emit_at(
                            iterable.span(),
                            opcode::opcode("GET_AITER").expect("GET_AITER 在表里"),
                            0,
                        );
                    }
                    self.mark_label(loop_label);
                    self.emit_at(
                        iterable.span(),
                        opcode::opcode("GET_ANEXT").expect("GET_ANEXT 在表里"),
                        0,
                    );
                    let send_label = self.new_label();
                    // **`LOAD_CONST` 要走带 `EXTENDED_ARG` 的那条** ✓（`as u8` 会截断 ✗；
                    // 这里当场入池 ✓ —— 与原来"先 `intern_constant` 再发"同一顺序 ✓）。
                    let none_index = self.intern_constant(Constant::None);
                    self.emit_indexed(iterable.span(), "LOAD_CONST", none_index);
                    // **有内联缓存的跳转要走 `emit_directed_jump`**（第 306 轮实测：
                    // `SEND` 带 1 格缓存 ✓ ⇒ 用 `emit_jump` 落点会偏 4 字节 ✗）。
                    // **标签落在 `SEND`**（round 231 与 `await` 同批修正 ✓）：参照 3.14 是
                    // `GET_ANEXT; LOAD_CONST None; L_send: SEND L_done; YIELD_VALUE 1; RESUME 3;
                    // JUMP_BACKWARD_NO_INTERRUPT L_send; L_done: END_SEND; NOT_TAKEN` ✓ ——
                    // **`POP_TOP` 不存在**（恢复后的值由 `SEND` 重送 ✓；先前多弹一格 + 跳回
                    // `GET_ANEXT` ✗ ⇒ 第二次 `send` 栈错位 ✓）。
                    // **`SEND` 的目标是"本次 await 完成"**（round 241 真 bug 修 ✗）：先前直接指向
                    // `exhausted`（循环出口）✗ ⇒ 第一格值就跳出循环、循环体一次都不跑
                    //（`async for i in agen(3): out.append(i)` 得 `[]` ✓）。
                    let await_done = self.new_label();
                    let region_start = self.unit.code.len();
                    self.mark_label(send_label);
                    self.emit_directed_jump(
                        iterable.span(),
                        opcode::opcode("SEND").expect("SEND 在表里"),
                        await_done,
                        false,
                    );
                    let region_end = self.unit.code.len();
                    self.emit_at(
                        iterable.span(),
                        opcode::opcode("YIELD_VALUE").expect("YIELD_VALUE 在表里"),
                        1,
                    );
                    self.emit_at(
                        iterable.span(),
                        opcode::opcode("RESUME").expect("RESUME 在表里"),
                        3,
                    );
                    self.emit_directed_jump(
                        iterable.span(),
                        opcode::opcode("JUMP_BACKWARD_NO_INTERRUPT")
                            .expect("JUMP_BACKWARD_NO_INTERRUPT 在表里"),
                        send_label,
                        true,
                    );
                    self.mark_label(await_done);
                    self.emit_at(
                        iterable.span(),
                        opcode::opcode("END_SEND").expect("END_SEND 在表里"),
                        0,
                    );
                    self.emit_at(
                        iterable.span(),
                        opcode::opcode("NOT_TAKEN").expect("NOT_TAKEN 在表里"),
                        0,
                    );
                    // **耗尽路径的异常表区间先存着**（round 241）：目标是收尾处那条
                    // `END_ASYNC_FOR`（那时才知道偏移 ✓）；`END_ASYNC_FOR` 在参照里是
                    // **回溯跳**（`BACKWARD_JUMPS` 含它）⇒ 用 arg 0（= 落到下一条 ✓）。
                    self.pending_async_for
                        .push((region_start, region_end, self.handler_depth + 1));
                } else {
                if matches!(iterable, Expression::Name(name, _) if name == ".0") {
                    let slot = self.slot_of(".0");
                    // 位点＝**整条 `for` 语句**（实测 `(i for i in g)` 里是生成器表达式的 `(11,25)` ✓）；
                    // 而紧随的 `FOR_ITER` 仍取 `iterable.span()` ＝原可迭代的 `(23,24)` ✓（两者不同 ✓）。
                    self.emit_indexed(*for_span, "LOAD_FAST", slot);
                } else {
                    self.emit_expression(iterable)?;
                    self.emit_at(
                        iterable.span(),
                        opcode::opcode("GET_ITER").expect("GET_ITER 在表里"),
                        0,
                    );
                }
                self.mark_label(loop_label);
                self.emit_jump(
                    iterable.span(),
                    opcode::opcode("FOR_ITER").expect("FOR_ITER 在表里"),
                    exhausted,
                );
                }
                // **元组目标**（第 118 轮）：先 `UNPACK_SEQUENCE <个数>`（位点＝**整段目标** ✓，
                //   实测 `n, line` ⇒ `(2,2,4,11)` ✓），再**按目标序**逐个存 ✓（走统一入口 ✓）。
                if !tuple_targets.is_empty() {
                    // **单个属性／下标目标** ✓（task-25 ✓）：`for d[k] in …`（参照只有"值 ← 一次
                    // `STORE_SUBSCR`" ✓，**不发** `UNPACK_SEQUENCE` ✓）⇒ 直接按目标存 ✓。
                    if tuple_targets.len() == 1
                        && matches!(
                            tuple_targets[0],
                            ForTarget::Attribute(..) | ForTarget::Subscript(..)
                        )
                    {
                        self.emit_for_target(&tuple_targets[0])?;
                    } else {
                    // **两个局部目标的超指令融合**（实测 `for a, b in xs` ⇒ `STORE_FAST_STORE_FAST`
                    //   ✓，与元组解包／推导式**同一编码口径** ✓，arg ＝ `(slot0 << 4) | slot1` ✓）
                    // **超指令融合只认"两项都是名字"** ✓（第 289 轮：目标现在可嵌套 ✗ ⇒
                    // 括号那一层要走递归 UNPACK ✓，不能融成一条 STORE_FAST_STORE_FAST ✗）；
                    // **带星 / 属性 / 下标目标也不融合** ✓（task-25 ✓）。
                    let fused = if tuple_targets.iter().any(|item| {
                        matches!(
                            item,
                            ForTarget::Starred(..)
                                | ForTarget::Attribute(..)
                                | ForTarget::Subscript(..)
                        )
                    }) {
                        None
                    } else if let [ForTarget::Name(first, _), ForTarget::Name(second, _)] =
                        tuple_targets.as_slice()
                    {
                        if self.kind == ScopeKind::Function
                            && self.plain_local_slot(first).is_some()
                            && self.plain_local_slot(second).is_some()
                            // **cell／free 目标同元组解包那条** ✗（槽里是 cell 对象 ✓ ⇒ 不能 `STORE_FAST`）。
                            && self.deref_slot(first).is_none()
                            && self.deref_slot(second).is_none()
                        {
                            let slot0 = self.slot_of(first);
                            let slot1 = self.slot_of(second);
                            if slot0 <= 15 && slot1 <= 15 {
                                Some((slot0, slot1))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let first_span = match &tuple_targets[0] {
                        ForTarget::Name(_, span) => *span,
                        ForTarget::Group(_, span) => *span,
                        ForTarget::Starred(_, span) => *span,
                        ForTarget::Attribute(_, _, span) => *span,
                        ForTarget::Subscript(_, _, span) => *span,
                    };
                    if let Some((slot0, slot1)) = fused {
                        self.emit_indexed(*target_span, "UNPACK_SEQUENCE", tuple_targets.len());
                        self.emit_at(
                            first_span,
                            opcode::opcode("STORE_FAST_STORE_FAST")
                                .expect("STORE_FAST_STORE_FAST 在表里"),
                            ((slot0 << 4) | slot1) as u8,
                        );
                    } else {
                        // **无星 ⇒ `UNPACK_SEQUENCE`；有星 ⇒ `UNPACK_EX`** ✓（task-25 ✓，同一入口）
                        self.emit_unpack_for_targets(tuple_targets, *target_span)?;
                    }
                    }
                } else {
                    match self.kind {
                        ScopeKind::Module | ScopeKind::Class => {
                            // **走统一入口**（第 117 轮）：`global` 声明的名字发 `STORE_GLOBAL` ✓
                            self.emit_store_name(*target_span, target);
                        }
                        ScopeKind::Function => {
                            // **cell／free 目标 ⇒ `STORE_DEREF`** ✓（task-25 ② 真 bug 修 ✓）：
                            // 这类目标的 localsplus 槽里放的是 **cell 对象** ✓ ⇒ `STORE_FAST` 会把它打掉 ✗
                            //（参照实测 `def f(xs): def g(): return x; for x in xs: …` ⇒ `cellvars=('x',)`
                            // ＋ `STORE_DEREF 2 x` ✓）；融合路（`STORE_FAST_LOAD_FAST`）对 cell 也不成立 ✓。
                            if let Some(deref) = self.deref_slot(target) {
                                self.emit_indexed(*target_span, "STORE_DEREF", deref);
                            } else {
                            let slot = self.slot_of(target);
                            // **超指令融合**（第 140 轮实测：生成器体 `for i in .0: yield i` ⇒
                            //   `STORE_FAST_LOAD_FAST 17` ＝ 槽1存、槽1取 ✓）。**保守**只认
                            //   "体第一条就是 `yield <同名局部>`"这一形态 ✓，别的一律发两条 ✓。
                            // **必须同时是"生成器体"**（可迭代是 `.0` ✓）：普通函数里
                            // `for i in x: yield i` 参照**不融合** ✗（夹具当场抓到 ✓）。
                            // 体第一条**立刻读同一槽**的两种形态（第 141 轮放宽 ✓）：
                            //   ① 直接 `yield i`；② `if cond: yield i`（生成器表达式带条件那条 ✓）。
                            let yields_target = |statement: &Statement| {
                                matches!(
                                    statement,
                                    Statement::Yield(Some(Expression::Name(name, _)), _)
                                        if name == target
                                )
                            };
                            let reads_target_first = match body.first() {
                                Some(statement) => {
                                    yields_target(statement)
                                        || matches!(
                                            statement,
                                            Statement::If { condition, then_body, else_body, .. }
                                                if else_body.is_empty()
                                                    // **条件的最左读必须是目标** ✓（第 412 轮，task-24 顺带 ✓）：
                                                    // 先前只看体里第一个 `yield` ✗ ⇒ `if len(n): yield n`
                                                    // 也融合 ✗ ⇒ `STORE_FAST_LOAD_FAST` 预压的 `n` 与
                                                    // 随后 `LOAD_GLOBAL len` 的次序相反 ✗ ⇒ 栈上顺序错 ⇒
                                                    // `list(x for x in xs if len(x))` 报
                                                    // `TypeError: 'str' object is not callable` ✗；
                                                    // 参照实测：条件以目标开头（`if n`／`if n > 0`／`if not n`）
                                                    // 才融合 `STORE_FAST_LOAD_FAST`，以全局名开头（`if len(n)`）
                                                    // 则发普通 `STORE_FAST` ✓。
                                                    && leftmost_name(condition)
                                                        .is_some_and(|name| name == target)
                                                    && then_body.first().is_some_and(yields_target)
                                        )
                                }
                                None => false,
                            };
                            // **槽 ≥ 16 不融合** ✓（同上：4 位装不下 ⇒ `as u8` 截断 ✗）。
                            let fuses = slot < 16
                                && matches!(iterable, Expression::Name(name, _) if name == ".0")
                                && reads_target_first;
                            if fuses {
                                self.emit_at(
                                    *target_span,
                                    opcode::opcode("STORE_FAST_LOAD_FAST")
                                        .expect("STORE_FAST_LOAD_FAST 在表里"),
                                    ((slot << 4) | slot) as u8,
                                );
                                // 体里那次读由这条抵消 ⇒ 记下来让 `Name` 发射处**免发** ✓
                                self.pending_fused_load = Some(slot);
                            } else {
                                self.emit_indexed(*target_span, "STORE_FAST", slot);
                            }
                            }
                        }
                    }
                }
                self.loops.push(LoopFrame {
                    continue_target: loop_label,
                    handler_depth: self.handler_depth,
                    is_for: true,
                    rest: rest.to_vec(),
                    block_depth: self.block_depth,
                    with_levels: self.with_exit_stack.len(),
                });
                self.in_loop_body = true;
                self.emit_block(body, false)?;
                self.loops.pop();
                // 体**必然终止**时这条回跳不可达 ⇒ 参照不发（实测 `for i in s:\n    continue\n`）；
                // 末尾那条"体不落到末尾的 `if`"由 `If` 臂代发 ⇒ 这里让位（判据见 helper 文档）。
                let tail_owned_by_if = tail_if_owns_back_edge(body);
                if !loop_body_terminates(body) && !tail_owned_by_if {
                    // 位置**沿用上一条指令**（参照的粘性 loc：回跳是合成指令，继承前一条的位点；
                    // 实测 `for i in s:\n    x = i\n` 的回跳与 `STORE_NAME x` 同为 `(2,2,4,5)`）
                    let back_span = self.last_span;
                    self.emit_directed_jump(
                        back_span,
                        opcode::opcode("JUMP_BACKWARD").expect("JUMP_BACKWARD 在表里"),
                        loop_label,
                        true,
                    );
                }
                self.mark_label(exhausted);
                if *is_async {
                    // **异步耗尽路径**（round 241）：`END_ASYNC_FOR` 收掉 async iterator 与异常 ✓
                    // （arg 0 ⇒ 落到下一条 ✓；正常路径只靠体的回跳，走不到这里 ✓），
                    // 再把它登记成 `SEND` 区间（`GET_ANEXT..SEND`）的异常处理目标 ✓
                    //（depth 里 aiter 那格要留 ⇒ `record_exception` 传 1 ✓）。
                    let handler = self.unit.code.len();
                    self.emit_at(
                        iterable.span(),
                        opcode::opcode("END_ASYNC_FOR").expect("END_ASYNC_FOR 在表里"),
                        0,
                    );
                    if let Some((region_start, region_end, depth)) = self.pending_async_for.pop() {
                        self.record_exception(region_start, region_end, handler, depth, false);
                    }
                } else {
                    // 实测：耗尽后 `END_FOR` ＋ `POP_ITER`（`END_FOR` 在 `POP_ITER` 之前，不是反过来）
                    self.emit_at(
                        iterable.span(),
                        opcode::opcode("END_FOR").expect("END_FOR 在表里"),
                        0,
                    );
                    self.emit_at(
                        iterable.span(),
                        opcode::opcode("POP_ITER").expect("POP_ITER 在表里"),
                        0,
                    );
                }
                // 实测：`for … else` 的 else 体紧接 `POP_ITER`（正常耗尽才走到这里）
                if !else_body.is_empty() {
                    self.emit_block(else_body, false)?;
                }
                // 无 `else` 时收尾取**可迭代对象**那段（实测 `for i in s:\n    x = i\n` 的收尾是 `s`
                // 的跨度）；有 `else` 时收尾跟着 else 那条路的最后一条走（实测 `…else:\n    y = 1\n`
                // 的收尾是 `y` 的跨度）⇒ 不覆盖
                if else_body.is_empty() {
                    self.epilogue_span = iterable.span();
                }
                Ok(())
            }
            _ => unreachable!("emit_statement_for 只接收 Statement::For"),
        }
    }

    /// `While` 语句的发射（从 `emit_statement_compound` 的臂原样搬来）。
    pub(crate) fn emit_statement_while(&mut self, statement: &Statement, rest: &[Statement]) -> Result<(), CompileError> {
        match statement {
            Statement::While {
                span: _,
                condition,
                body,
                else_body,
            } => {
                let condition_span = condition.span();
                let start = self.new_label();
                let after = self.new_label();
                // **常量条件 `while True:`**（第 123 轮实测）：条件那串换一条 `NOP`（位点＝`True` 那条 ✓）
                //   ⇒ 体 ⇒ 回跳指到 `NOP` ✓（实测 `JUMP_BACKWARD 5` 回到 `NOP`）。只在无 `else` 时 ✓。
                if else_body.is_empty()
                    && matches!(condition, Expression::Constant(Constant::Bool(true), _))
                {
                    self.mark_label(start);
                    // **条件那条常量仍要入池**（实测参照常量池里有 bool:True ✓，即使测试被消去 ✓）
                    self.intern_constant(Constant::Bool(true));
                    self.emit_at(condition_span, opcode::opcode("NOP").expect("NOP 在表里"), 0);
                    self.loops.push(LoopFrame {
                        continue_target: start,
                        handler_depth: self.handler_depth,
                        is_for: false,
                        rest: rest.to_vec(),
                        block_depth: self.block_depth,
                    with_levels: self.with_exit_stack.len(),
                    });
                    self.in_loop_body = true;
                    self.emit_block(body, false)?;
                    self.loops.pop();
                    self.emit_directed_jump(
                        self.last_span,
                        opcode::opcode("JUMP_BACKWARD").expect("JUMP_BACKWARD 在表里"),
                        start,
                        true,
                    );
                    self.mark_label(after);
                    return Ok(());
                }
                self.mark_label(start);
                self.emit_condition_jump_to(condition, false, after)?;
                self.loops.push(LoopFrame {
                    continue_target: start,
                    handler_depth: self.handler_depth,
                    is_for: false,
                    rest: rest.to_vec(),
                    block_depth: self.block_depth,
                    with_levels: self.with_exit_stack.len(),
                });
                self.in_loop_body = true;
                self.emit_block(body, false)?;
                self.loops.pop();
                // **同口径**（与 `for` 一致 ✓，判据见 helper 文档）。
                let tail_owned_by_if = tail_if_owns_back_edge(body);
                if !loop_body_terminates(body) && !tail_owned_by_if {
                    // 位置**沿用上一条指令**（同 `for`；实测与 `STORE_NAME x` 同为 `(2,2,4,5)`）
                    let back_span = self.last_span;
                    self.emit_directed_jump(
                        back_span,
                        opcode::opcode("JUMP_BACKWARD").expect("JUMP_BACKWARD 在表里"),
                        start,
                        true,
                    );
                }
                self.mark_label(after);
                // 实测：`while … else` 的 else 体**紧接退出标签**（没有额外跳转）
                if !else_body.is_empty() {
                    self.emit_block(else_body, false)?;
                }
                // 无 `else` 时收尾取**条件那一段**（实测 `while a:\n    x = 1\n` 的收尾是条件的跨度）；
                // 有 `else` 时收尾跟着 else 那条路的最后一条走（实测 `while a:\n    x = 1\nelse:\n    y = 2\n`）
                if else_body.is_empty() {
                    self.epilogue_span = condition_span;
                }
                Ok(())
            }
            _ => unreachable!("emit_statement_while 只接收 Statement::While"),
        }
    }

    /// `If` 语句的发射（从 `emit_statement_compound` 的臂原样搬来）。
    pub(crate) fn emit_statement_if(&mut self, statement: &Statement, rest: &[Statement]) -> Result<(), CompileError> {
        match statement {
            Statement::If {
                span: _,
                condition,
                then_body,
                else_body,
            } => {
                // `JUMP_FORWARD`（有 else 且无隐式 return 时那条）要用条件跨度
                let condition_span = condition.span();
                // **先读**"这是作用域末尾那条 `if`"的标志：发体的 `emit_block` 会把它重置
                // （`emit_block` 现在按语句自己维护该标志）⇒ 发完再读就永远是 false
                let implicit = self.if_implicit_return;
                // **For/If 联合窥孔**（第 248 轮实测）：循环体**最后一条**、无 `else`、体**不落到末尾**
                // （`return`／`break`／`continue`）⇒ 参照把条件**取反**、**回边放在不成立那条**，
                // 体直接落到末尾：`POP_JUMP_IF_TRUE → 体; NOT_TAKEN; JUMP_BACKWARD → 循环头; 体`
                // **第 141 轮放宽**：不再要求体"必然终止" ✓ —— 生成器体里 `if cond: yield i` 的体
                // 是**落到末尾**的 ✓，参照照样反转（实测 `POP_JUMP_IF_TRUE → 体; NOT_TAKEN;
                //   JUMP_BACKWARD → 循环头; 体` ✓）。
                let inverted = self.loop_last_if
                    && else_body.is_empty()
                    && self.loops.last().is_some();
                if crate::diag::flag_site!("PYAWA_INVERTED_DEBUG") {
                    eprintln!(
                        "[inverted] loop_last_if={} else_empty={} loops_len={}",
                        self.loop_last_if, else_body.is_empty(), self.loops.len()
                    );
                }
                let saved_collect = self.collect_condition_exits;
                // **条件出口的落点是"本条 if"私有的**（task-63 真 bug 修 ✗）：`condition_landings`
                // 是发射器上的共享队列，而 `take` 发生在**体发完之后** ⇒ 体里若还有 `if`
                // （典型：`if A and B and C:` 体内的 `if`），内层 `take` 会把**外层**的落点
                // 一起拿走 ⇒ 外层前两个假出口被回填到**体内**（UnboundLocalError 的根因 ✓）。
                // 所以在发条件之前记下队列长度，发完之后立刻 `split_off` 出"本条自己的"落点 ✓。
                let landings_base = self.condition_landings.len();
                // **"块尾的条件出口各带一份收尾副本"还得块本身在尾位**（第 279 轮修 ✗）：
                // 先前只看"本条 `if` 是块里最后一条" ✗ ⇒ **嵌套**在非尾块里的 `if` 也会给出口
                // 建独立落点 ✗，而那些落点由 `flush_condition_copies` 排在**收尾之后** ✗
                // ⇒ 跳转落到 `LOAD_CONST None; RETURN_VALUE`（**空栈** ⇒ `StackUnderflow` ✗，
                //   或返回值被当成 `None` ✗）。实测原形：`Lib/importlib/_bootstrap.py` 的
                // `_spec_from_module`（`if origin is None:` 里那段 `if not origin and …` ✓）。
                self.collect_condition_exits =
                    else_body.is_empty() && rest.is_empty() && self.block_tail && !inverted;
                let skip = self.emit_condition_jump(condition, inverted)?;
                self.collect_condition_exits = saved_collect;
                // 本条 `if` 自己的条件出口（内层 `if` 的落点不会混进来 ✓）
                let own_landings = self.condition_landings.split_off(landings_base);
                // **粘性继承**：条件那串发完之后"最后一条指令"的位置（`if a:` 是 `a`、`if not a:`
                // 是 `a`（`not` 被折进跳转 ⇒ 末条是操作数））。无 `else` 的 `if` 收尾就用它（实测）
                let condition_tail = self.last_span;
                if inverted {
                    // 回边由**本臂**代发（循环臂会让位）；位点沿用上一条（合成指令的粘性）
                    let loop_target = self
                        .loops
                        .last()
                        .expect("刚判过在循环里")
                        .continue_target;
                    let back_span = self.last_span;
                    self.emit_directed_jump(
                        back_span,
                        opcode::opcode("JUMP_BACKWARD").expect("JUMP_BACKWARD 在表里"),
                        loop_target,
                        true,
                    );
                    // **反转分支里三条合成指令的位点取"体那边"**（第 142 轮实测：参照给体那条语句的
                    //   跨度 `(2,2,15,16)` ✓，而不是条件那段 `(2,2,31,36)` ✗）⇒ 条件跳转与 `NOT_TAKEN`
                    //   是按条件跨度发的 ✓，这里把**末尾三条**（跳转／`NOT_TAKEN`／回边）改写为体的跨度 ✓。
                    // 只认我们合成的生成器体形态（`Yield(_, span)` ✓），其它形态**一律不动** ✓（保守 ✓）
                    let body_span = match then_body.first() {
                        Some(Statement::Yield(_, span)) => Some(*span),
                        _ => None,
                    };
                    if let Some(body_span) = body_span {
                        let count = self.unit.positions.len();
                        for index in count.saturating_sub(3)..count {
                            self.unit.positions[index] = (
                                Some(body_span.line_start),
                                Some(body_span.line_end),
                                Some(body_span.col_start),
                                Some(body_span.col_end),
                            );
                        }
                    }
                    self.mark_label(skip);
                    self.emit_block(then_body, false)?;
                    return Ok(());
                }
                self.clause_condition_tail = condition_tail;
                self.clause_had_else = !else_body.is_empty();
                // **分支体是不是尾块**（第 279 轮）：本条 `if` 是块里最后一条（`rest` 空 ✓）**且**
                // 本块本身在尾位 ⇒ 分支落下去就走到作用域末尾 ✓（只有这时才补隐式 `return` ✓）。
                let branch_tail = self.block_tail && rest.is_empty();
                self.emit_block(then_body, branch_tail)?;
                // **体那条路能落下来才补隐式 return**（实测 `def f(x):\n    if x:\n        return 1\n`
                // 的体里没有收尾对；`class C: def m(self, x): if x: self.a = 1` 才有）
                if implicit && !block_terminates(then_body) {
                    self.emit_implicit_return();
                }
                if else_body.is_empty() {
                    let landings = own_landings;
                    if rest.is_empty() {
                        for landing in landings {
                            self.pending_condition_copies
                                .push((landing, Vec::new(), condition_span));
                        }
                    } else {
                        // **`rest` 非空时，落点就是"条件出口"＝块尾**（第 129 轮实测修）：
                        // 此前这些标签被 `take` 之后**静默丢弃** ✗ ⇒ 收尾回填时报
                        // "跳转目标标签从未落点" ✓（最小复现 target/probe/x1.py ✓：
                        //  嵌套 if ＋ 条件带 and ＋ 体内终止语句之后还有语句 ✓）。
                        // 把它们**就地落到当前位置**（与 `skip` 同一处）✓ —— 它们本就是这个出口 ✓。
                        for landing in landings {
                            self.mark_label(landing);
                        }
                    }
                    self.mark_label(skip);
                } else if implicit {
                    // 分支末尾有隐式 `return` ⇒ then 分支**不会**落到 else（实测：这条 `if` 不发
                    // `JUMP_FORWARD`）；两个分支都 return ⇒ 模块末尾也没有可落到的路径
                    // ⇒ 收尾那两条也**不补**（实测）
                    self.mark_label(skip);
                    // `elif` 链（`else:` 里**只有**一条 `if`）：整条链的**尾巴（末尾那对隐式 return）
                    // 由最外层补一次**——嵌套的那条 `if` 自己在 else 路径上也要补，那就会一层一层多出来
                    // （实测：n 条分支的参照收尾 pair 数 ＝ n ＋ 1）
                    let chain = else_body.len() == 1
                        && matches!(else_body.first(), Some(Statement::If { .. }));
                    let saved = self.suppress_chain_tail;
                    self.suppress_chain_tail = chain;
                    self.emit_block(else_body, branch_tail)?;
                    self.suppress_chain_tail = saved;
                    if !saved {
                        // **`elif` 链**的尾巴取**最后一个子句的条件尾**（实测 `if/elif` 的尾巴是 `elif`
                        // 那个条件）；`if/else` 的尾巴**不覆盖**（它跟着 else 那条路的最后一条走）
                        if chain && !self.clause_had_else {
                            self.last_span = self.clause_condition_tail;
                        }
                        if !block_terminates(else_body) {
                            self.emit_implicit_return();
                        }
                    }
                    // **尾巴只由一边拥有** ✓（第 199 轮修 ✗）：`else` **不终止** ⇒ 上面那条**隐式 return**
                    // 已经把尾巴发了 ✓ ⇒ 这里 `false` ✓；`else` **终止**而 `then` 不终止 ⇒ 尾巴交给
                    // **作用域收尾** ✓ ⇒ `true` ✓（参照实测：`if …: x = 1 / else: raise` 在模块末尾
                    // **发了** `LOAD_CONST None; RETURN_VALUE` ✓，位置取**最后一条语句**的跨度 ✓）。
                    self.epilogue_needed = if block_terminates(else_body) {
                        !block_terminates(then_body)
                    } else {
                        false
                    };
                } else {
                    let after = self.new_label();
                    self.emit_jump(
                        condition_span,
                        opcode::opcode("JUMP_FORWARD").expect("JUMP_FORWARD 在表里"),
                        after,
                    );
                    self.mark_label(skip);
                    self.emit_block(else_body, branch_tail)?;
                    self.mark_label(after);
                }
                if else_body.is_empty() {
                    // 无 `else` 时收尾**沿用条件那串的最后一条指令**（实测 `if a:\n    x = 1\n`
                    // 的收尾是 `(1,1,3,4)`、`if not a:` 是 `(1,1,7,8)` = 那个 `a`；
                    // 有 `else` 时收尾跟着 else 那条路的最后一条走，故不覆盖）
                    self.epilogue_span = condition_tail;
                }
                Ok(())
            }
            // **属性赋值**（实测）：先压**值**，再压**对象**，然后 `STORE_ATTR <名字下标>`
            _ => unreachable!("emit_statement_if 只接收 Statement::If"),
        }
    }
}

