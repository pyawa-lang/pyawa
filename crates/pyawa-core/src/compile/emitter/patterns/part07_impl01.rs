// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Emitter {
    pub(crate) fn store_target(&mut self, span: Span, name: &str) {
        match self.kind {
            ScopeKind::Module | ScopeKind::Class => {
                self.emit_store_name(span, name);
            }
            ScopeKind::Function => {
                // **`global` 声明的名字不能走 `STORE_FAST`** ✓（第 263 轮真 bug ✗）：先前这里**直接**
                // `slot_of` ＋ `STORE_FAST` ✗ ⇒ 它把全局名**追加成本地** ✗ ⇒ ① 布局整体错位（序言的
                // `MAKE_CELL` 槽号随之作废 ✗）；② 语义也错（写局部而没写全局 ✗）。实测：
                // `Lib/posixpath.py` 的 `expandvars` 有 `global _varsub, _varsubb` ✓，正是它坏掉的 ✓。
                if self.global_names.iter().any(|item| item == name) {
                    self.emit_store_name(span, name);
                } else if self.deref_slot(name).is_some() {
                    // **cell／自由变量同理**（第 343 轮）：它也不进 `varnames` ✗ ⇒ 先前这条快路
                    // 会给它发 `STORE_FAST <一个不是它的槽>` ✗ ⇒ 闭包读到的永远是空 cell ✓
                    // （实测：`def outer(): total = 0; def bump(): return total; total = 10` ⇒
                    //  `bump()` 报 `cannot access free variable 'total'` ✗）。交给 `emit_store_name`
                    // 统一走 `STORE_DEREF` ✓。
                    self.emit_store_name(span, name);
                } else {
                    let slot = self.slot_of(name);
                    self.emit_indexed(span, "STORE_FAST", slot);
                }
            }
        }
    }

    /// **`match` 模式的判定**（第 290 轮）：命中 ⇒ 落到 `matched` ✓；不命中 ⇒ 跳 `next_case` ✓；
    /// **主语留在栈上** ✓（字面量那一档用 `COPY 1` 复制一份比 ✓，照参照 `dis` 实测 ✓）。
    pub(crate) fn emit_pattern_test(
        &mut self,
        pattern: &Pattern,
        next_case: usize,
        matched: usize,
    ) -> Result<(), CompileError> {
        match pattern {
            Pattern::Literal(constant, span) => {
                self.emit_named(*span, "COPY", 1);
                let index = self.intern_constant(constant.clone());
                self.emit_indexed(*span, "LOAD_CONST", index);
                // 参照实测：`None`／`True`／`False` 走 `IS_OP 0` ✓，其余走 `COMPARE_OP 88`（`bool(==)` ✓）
                if matches!(constant, Constant::None | Constant::Bool(_)) {
                    self.emit_named(*span, "IS_OP", 0);
                } else {
                    self.emit_named(*span, "COMPARE_OP", 88);
                }
                self.emit_jump(*span, opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"), next_case);
                self.emit_named(*span, "NOT_TAKEN", 0);
                Ok(())
            }
            // **值模式**（第 300 轮）：与字面量模式**同形**（逐条 `dis` 实测）。
            Pattern::Value(expression, span) => {
                self.emit_named(*span, "COPY", 1);
                self.emit_expression(expression)?;
                self.emit_named(*span, "COMPARE_OP", 88);
                self.emit_jump(
                    *span,
                    opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"),
                    next_case,
                );
                self.emit_named(*span, "NOT_TAKEN", 0);
                Ok(())
            }
            // **类模式**（第 300 轮那档；第 301 轮补上**子模式**）：形状照参照 `dis` 实测走，
            // 进入时**栈顶就是待测的值**（主语或某个子值），出来时它被**消费干净** ✓。
            Pattern::Class { .. } => {
                // **顶层的待测值就是主语** ✓ ⇒ `false`：不在这里收走它 ✓（这一条 `case`
                // "命中之后"那段会 `POP_TOP` 主语 ✓ —— 这里再收一次就是**双重弹栈** ⇒ `StackUnderflow` ✗）。
                self.emit_class_pattern(pattern, next_case, matched, false)?;
                Ok(())
            }
            // **序列模式／映射模式**（task-37）：主语留在栈上（helper 自己 `COPY 1` 一份来测 ✓；
            // 失败路也把那份复制收干净 ⇒ 下一条 `case` 照常看到主语 ✓）。
            Pattern::Sequence { .. } => self.emit_sequence_pattern(pattern, next_case, matched, false),
            Pattern::Mapping { .. } => self.emit_mapping_pattern(pattern, next_case, matched, false),
            // 星号项只该在序列模式的 items 里（解析器保证 ⇒ 到这儿是内部错误）。
            Pattern::Star(_, span) => Err(CompileError::Unsupported(format!(
                "`*` 项只能出现在序列模式里（第 {} 行）",
                span.line_start
            ))),
            // **`as` 模式**（task-45；C1 日常面修 ✗）：**绑定交给 `emit_statement_match`**
            // （与 `Capture` 同口径：命中后 `COPY 1; STORE 名字` ⇒ 守卫看得见名字、主语仍留在栈上 ✓）。
            // 先前在这里 `COPY 1; <子模式>; store_target` ✗ —— 子模式成功会 `JUMP matched`，
            // **跳过**后面的 `store_target` ⇒ 名字永远没绑（`case int() as n if n > 10` 实测
            // `UnboundLocalError` ✗）。
            Pattern::As(inner, _name, _span) => self.emit_pattern_test(inner, next_case, matched),
            // 捕获与通配**一定命中** ✓（没有判定指令 ✓）
            Pattern::Capture(_, _) | Pattern::Wildcard(_) => Ok(()),
            Pattern::Or(alternatives, span) => {
                let count = alternatives.len();
                for (index, alternative) in alternatives.iter().enumerate() {
                    // 最后一个备选的不命中目标是**下一条 `case`** ✓；前面几个先落到本地失败标签 ✓
                    let failure = if index + 1 == count {
                        next_case
                    } else {
                        self.new_label()
                    };
                    self.emit_pattern_test(alternative, failure, matched)?;
                    if index + 1 < count {
                        // 这个备选命中 ⇒ 直接去 `matched` ✓
                        self.emit_jump(*span, opcode::opcode("JUMP_FORWARD").expect("表里有"), matched);
                        self.emit_named(*span, "NOT_TAKEN", 0);
                        self.mark_label(failure);
                    }
                }
                Ok(())
            }
        }
    }

    /// **类模式的判定**（第 300／301 轮）：进入时栈顶是待测值，**出来时它被消费干净** ✓；
    /// 命中走 `on_match`、不命中走 `failure` ✓（两条路的栈都已清平 ✓）。
    ///
    /// 形状照参照 `dis` 实测：
    /// `COPY 1; <类>; LOAD_CONST <关键字名元组>; MATCH_CLASS <位置个数>; COPY 1;
    ///  POP_JUMP_IF_NONE <不命中>; NOT_TAKEN; UNPACK_SEQUENCE <总数>`，随后逐个子模式判定 ✓。
    /// 子模式的失败点**各自就地清理**（不另设共享清理块 —— 语义同参照 ✓，形状如实登记为不同 ✓）。
    pub(crate) fn emit_class_pattern(
        &mut self,
        pattern: &Pattern,
        failure: usize,
        on_match: usize,
        consume_value: bool,
    ) -> Result<(), CompileError> {
        let Pattern::Class {
            class,
            positional,
            keywords,
            span,
        } = pattern
        else {
            unreachable!("只给类模式调")
        };
        let total = positional.len() + keywords.len();
        self.emit_named(*span, "COPY", 1);
        self.emit_expression(class)?;
        let names: Vec<Constant> = keywords
            .iter()
            .map(|(name, _)| Constant::Str(name.clone()))
            .collect();
        let names_index = self.intern_constant(Constant::Tuple(names));
        self.emit_indexed(*span, "LOAD_CONST", names_index);
        self.emit_indexed(*span, "MATCH_CLASS", positional.len());
        self.emit_named(*span, "COPY", 1);
        let none_path = self.new_label();
        self.emit_jump(
            *span,
            opcode::opcode("POP_JUMP_IF_NONE").expect("表里有"),
            none_path,
        );
        self.emit_named(*span, "NOT_TAKEN", 0);
        // **总是发**（C1 日常面修 ✗）：`case int() as n` 的参照字节码里就有 `UNPACK_SEQUENCE 0`
        // （把 `MATCH_CLASS` 的结果元组收掉 ✓）；先前 total==0 跳过 ⇒ 结果元组留栈 ⇒
        // `as` 绑定拿到的是 `()`、嵌套空类模式也会把残渣留给下一条 case ✗。
        self.emit_indexed(*span, "UNPACK_SEQUENCE", total);
        // 逐个测：第 k 个子模式失败时，栈上还剩 `total - k - 1` 个已展开值，外加**待测值本身** ✓
        let mut sub_patterns: Vec<&Pattern> = positional.iter().collect();
        sub_patterns.extend(keywords.iter().map(|(_, sub)| sub));
        for (index, sub) in sub_patterns.iter().enumerate() {
            let remaining = total - index - 1;
            let failed = self.new_label();
            let next = self.new_label();
            self.emit_subpattern_test(sub, failed, next)?;
            self.emit_jump(*span, opcode::opcode("JUMP_FORWARD").expect("表里有"), next);
            self.mark_label(failed);
            // 失败现场：已展开的 `remaining` 个值 ✓ ＋ **只有嵌套**才连待测值一起收 ✓
            //（顶层那份待测值就是**主语** ⇒ 下一条 `case` 要用它 ✗ —— 多收一格就是 `StackUnderflow` ✗）。
            let pops = remaining + usize::from(consume_value);
            for _ in 0..pops {
                self.emit_named(*span, "POP_TOP", 0);
            }
            self.emit_jump(
                *span,
                opcode::opcode("JUMP_FORWARD").expect("表里有"),
                failure,
            );
            self.mark_label(next);
        }
        // 全过 ⇒ 待测值还在栈上：**嵌套子模式**要把它收走 ✓（`consume_value`）；
        // **顶层**那份是主语、留给这条 `case` 的"命中之后"收 ✓。
        if consume_value {
            self.emit_named(*span, "POP_TOP", 0);
        }
        self.emit_jump(*span, opcode::opcode("JUMP_FORWARD").expect("表里有"), on_match);
        // **`MATCH_CLASS` 说不命中**：`POP_JUMP_IF_NONE` 已经弹掉一格 ✓ ⇒ 这里**只**弹剩下那个
        // `None` ✓；**待测值要留着** ✗（顶层的待测值就是主语 ⇒ 下一条 `case` 要用它 ✓；
        // 嵌套时由**外层**的失败清理连它一起收 ✓）。第 301 轮在这里多弹了一格 ⇒ `StackUnderflow` ✗。
        self.mark_label(none_path);
        self.emit_named(*span, "POP_TOP", 0);
        // **嵌套**时待测值（子值）也要在这里收掉 ✓：它的失败出口直接去**外层**的清理 ✓，
        // 而外层只按"已展开的剩余值"计数 ✗（把子值留成残渣 ⇒ 下一条 `case` 的栈被污染 ✗ ——
        // 实测症状：`case Box():` 对 `Box(9)` 明明该命中却落到 `_` ✗）。
        if consume_value {
            self.emit_named(*span, "POP_TOP", 0);
        }
        self.emit_jump(
            *span,
            opcode::opcode("JUMP_FORWARD").expect("表里有"),
            failure,
        );
        Ok(())
    }

    /// **类模式里的一个子模式**（第 301 轮）：栈顶是它的值，**测完消费掉** ✓（不留残渣 ✓）；
    /// 命中走 `on_match`、不命中走 `failure` ✓。
    pub(crate) fn emit_subpattern_test(
        &mut self,
        pattern: &Pattern,
        failure: usize,
        on_match: usize,
    ) -> Result<(), CompileError> {
        match pattern {
            // 字面量／值：**把栈顶那个值直接比掉**（参照实测：子模式这里**没有** `COPY 1` ✓）
            Pattern::Literal(constant, span) => {
                let index = self.intern_constant(constant.clone());
                self.emit_indexed(*span, "LOAD_CONST", index);
                if matches!(constant, Constant::None | Constant::Bool(_)) {
                    self.emit_named(*span, "IS_OP", 0);
                } else {
                    self.emit_named(*span, "COMPARE_OP", 88);
                }
                self.emit_jump(
                    *span,
                    opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"),
                    failure,
                );
                self.emit_named(*span, "NOT_TAKEN", 0);
                Ok(())
            }
            Pattern::Value(expression, span) => {
                self.emit_expression(expression)?;
                self.emit_named(*span, "COMPARE_OP", 88);
                self.emit_jump(
                    *span,
                    opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"),
                    failure,
                );
                self.emit_named(*span, "NOT_TAKEN", 0);
                Ok(())
            }
            // **`as` 模式**（task-45；C1 日常面修 ✗）：栈顶是待测值 ⇒ `COPY 1` 给子模式测，
            // **子模式成功要先落到本地标签**再绑定 ✓ —— 先前直接把 `on_match` 传进去 ✗
            // ⇒ 内层成功跳 `on_match` 会跳过 `store_target`（顶层 `case ... as n if` 的真 bug 同源）。
            Pattern::As(inner, name, span) => {
                self.emit_named(*span, "COPY", 1);
                let bound = self.new_label();
                self.emit_subpattern_test(inner, failure, bound)?;
                self.mark_label(bound);
                self.store_target(*span, name);
                Ok(())
            }
            // 捕获：`STORE` 直接吃掉它 ✓（一定命中）；通配：`POP_TOP` ✓
            Pattern::Capture(name, span) => {
                self.emit_store_name(*span, name);
                Ok(())
            }
            Pattern::Wildcard(span) => {
                self.emit_named(*span, "POP_TOP", 0);
                Ok(())
            }
            // 嵌套类模式 ✓（`case ast.Return(value=ast.Name())` 就是它）
            Pattern::Class { .. } => self.emit_class_pattern(pattern, failure, on_match, true),
            // **嵌套序列／映射**（task-37）：进入时栈顶是它的值；测完把它消费掉 ✓
            Pattern::Sequence { .. } => self.emit_sequence_pattern(pattern, failure, on_match, true),
            Pattern::Mapping { .. } => self.emit_mapping_pattern(pattern, failure, on_match, true),
            Pattern::Star(_, span) => Err(CompileError::Unsupported(format!(
                "`*` 项只能出现在序列模式里（第 {} 行）",
                span.line_start
            ))),
            // **子模式里的或模式**（task-37 补 ✓；参照实测形状 `_pyrepl/utils.py:242`）：
            // 每个备选先 `COPY 1` 复制一份值来测（测完那份被消费 ✓，原值留给下一个备选 ✓）；
            // 任一备选命中 ⇒ 丢掉原值、跳 `on_match` ✓；全不中 ⇒ 跳 `failure` ✓。
            Pattern::Or(alternatives, span) => {
                let success = self.new_label();
                for alternative in alternatives {
                    self.emit_named(*span, "COPY", 1);
                    let failed = self.new_label();
                    self.emit_subpattern_test(alternative, failed, success)?;
                    self.emit_jump(
                        *span,
                        opcode::opcode("JUMP_FORWARD").expect("表里有"),
                        success,
                    );
                    self.mark_label(failed);
                }
                // 全不中：**子模式的契约是"把值消费掉"** ✓ ⇒ 原值那份也弹掉再走失败 ✓
                //（否则失败路会把它留给下一条 case 的栈 ⇒ 污染 ✓）。
                self.emit_named(*span, "POP_TOP", 0);
                self.emit_jump(
                    *span,
                    opcode::opcode("JUMP_FORWARD").expect("表里有"),
                    failure,
                );
                self.mark_label(success);
                // 命中：原值那份也消费掉（子模式的契约 ✓）
                self.emit_named(*span, "POP_TOP", 0);
                self.emit_jump(
                    *span,
                    opcode::opcode("JUMP_FORWARD").expect("表里有"),
                    on_match,
                );
                Ok(())
            }
        }
    }

    /// 发**小整数常量**（`GET_LEN` 的比较用）：≤255 走 `LOAD_SMALL_INT` ✓，更大走 `LOAD_CONST`。
    pub(crate) fn  emit_small_length(&mut self, span: Span, value: usize) {
        if value <= 255 {
            self.emit_named(span, "LOAD_SMALL_INT", value as u8);
        } else {
            let index = self.intern_constant(Constant::Int(value as i64));
            self.emit_indexed(span, "LOAD_CONST", index);
        }
    }

    /// 失败清理：先弹掉**还没测的项**，再按需弹掉保留的原值（嵌套时 ✓；顶层是主语、要留给下一条 `case` ✓）。
    pub(crate) fn  emit_pattern_failure_cleanup(&mut self, span: Span, remaining: usize, consume_value: bool) {
        for _ in 0..remaining {
            self.emit_named(span, "POP_TOP", 0);
        }
        if consume_value {
            self.emit_named(span, "POP_TOP", 0);
        }
    }

    /// 映射模式的**键元组**：全字面量 ⇒ `LOAD_CONST (键…)`（参照同形 ✓）；含值模式 ⇒ 逐个求值再
    /// `BUILD_TUPLE` ✓。
    pub(crate) fn  emit_mapping_keys(
        &mut self,
        span: Span,
        items: &[(Pattern, Pattern)],
    ) -> Result<(), CompileError> {
        let all_literals = items
            .iter()
            .all(|(key, _)| matches!(key, Pattern::Literal(_, _)));
        if all_literals {
            let mut constants: Vec<Constant> = Vec::with_capacity(items.len());
            for (key, _) in items {
                match key {
                    Pattern::Literal(constant, _) => constants.push(constant.clone()),
                    _ => unreachable!("上面刚判过全是字面量"),
                }
            }
            let index = self.intern_constant(Constant::Tuple(constants));
            self.emit_indexed(span, "LOAD_CONST", index);
            return Ok(());
        }
        for (key, _) in items {
            match key {
                Pattern::Literal(constant, key_span) => {
                    let index = self.intern_constant(constant.clone());
                    self.emit_indexed(*key_span, "LOAD_CONST", index);
                }
                Pattern::Value(expression, _) => self.emit_expression(expression)?,
                _ => unreachable!("解析器保证映射键只有字面量／值模式"),
            }
        }
        self.emit_indexed(span, "BUILD_TUPLE", items.len());
        Ok(())
    }

    /// **序列模式的判定**（task-37）。进入时栈顶是待测值；`consume_value` 为真时（嵌套）
    /// **连它一起消费**，为假时（顶层）**留着**（那是主语 ⇒ 下一条 `case` 也要用 ✓）。
    ///
    /// 形状照参照 3.14.4 实测：`MATCH_SEQUENCE; POP_JUMP_IF_FALSE; NOT_TAKEN; GET_LEN;
    /// LOAD_SMALL_INT n; COMPARE_OP 72(==)［有 star ⇒ 172(>=)］; POP_JUMP_IF_FALSE; NOT_TAKEN;
    /// UNPACK_SEQUENCE n`／`UNPACK_EX`／空序列 `POP_TOP`。**与参照的差别**（如实登记）：
    /// 参照把主语自己交给解包（成功路主语消失），这里 `COPY 1` 保留主语 ⇒ 与既有 `case` 骨架
    /// 的"主语一直留在栈上"约定一致 ✓（指令序列多一条 `COPY 1`）。
    pub(crate) fn emit_sequence_pattern(
        &mut self,
        pattern: &Pattern,
        failure: usize,
        on_match: usize,
        consume_value: bool,
    ) -> Result<(), CompileError> {
        let Pattern::Sequence { items, span } = pattern else {
            unreachable!("只给序列模式调")
        };
        let span = *span;
        let total_slots = items.len();
        let star_index = items
            .iter()
            .position(|item| matches!(item, Pattern::Star(_, _)));
        // [原值] ⇒ [原值, 副本]（副本交给判定／解包 ✓）
        self.emit_named(span, "COPY", 1);
        self.emit_named(span, "MATCH_SEQUENCE", 0);
        let head_failure = self.new_label();
        self.emit_jump(
            span,
            opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"),
            head_failure,
        );
        self.emit_named(span, "NOT_TAKEN", 0);
        if let Some(index) = star_index {
            let minimum = total_slots - 1;
            if minimum > 0 {
                self.emit_named(span, "GET_LEN", 0);
                self.emit_small_length(span, minimum);
                // `>=`（参照实测 `COMPARE_OP 172` ✓）
                self.emit_named(span, "COMPARE_OP", 172);
                self.emit_jump(
                    span,
                    opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"),
                    head_failure,
                );
                self.emit_named(span, "NOT_TAKEN", 0);
            }
            let before = index;
            let after = total_slots - index - 1;
            self.emit_indexed(span, "UNPACK_EX", before | (after << 8));
        } else {
            self.emit_named(span, "GET_LEN", 0);
            self.emit_small_length(span, total_slots);
            // `==`（参照实测 `COMPARE_OP 72` ✓）
            self.emit_named(span, "COMPARE_OP", 72);
            self.emit_jump(
                span,
                opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"),
                head_failure,
            );
            self.emit_named(span, "NOT_TAKEN", 0);
            if total_slots == 0 {
                self.emit_named(span, "POP_TOP", 0);
            } else {
                self.emit_indexed(span, "UNPACK_SEQUENCE", total_slots);
            }
        }
        // 逐项判定（书写顺序 ⇒ 栈顶就是 items[0] ✓）
        for (index, item) in items.iter().enumerate() {
            let remaining = total_slots - index - 1;
            let failed = self.new_label();
            let next = self.new_label();
            if let Pattern::Star(inner, _) = item {
                // 星号那一格：按捕获／通配消费栈顶 ✓（`*名字` ⇒ STORE；`*_` ⇒ POP_TOP）
                self.emit_subpattern_test(inner, failed, next)?;
            } else {
                self.emit_subpattern_test(item, failed, next)?;
            }
            self.emit_jump(
                span,
                opcode::opcode("JUMP_FORWARD").expect("表里有"),
                next,
            );
            self.mark_label(failed);
            self.emit_pattern_failure_cleanup(span, remaining, consume_value);
            self.emit_jump(
                span,
                opcode::opcode("JUMP_FORWARD").expect("表里有"),
                failure,
            );
            self.mark_label(next);
        }
        // 全部命中：栈上是原值（嵌套时消费掉它 ✓）
        if consume_value {
            self.emit_named(span, "POP_TOP", 0);
        }
        self.emit_jump(
            span,
            opcode::opcode("JUMP_FORWARD").expect("表里有"),
            on_match,
        );
        // 序列判定／长度判定失败：栈是 [原值, 副本] ⇒ 收掉副本（＋按需收原值）
        self.mark_label(head_failure);
        self.emit_named(span, "POP_TOP", 0);
        if consume_value {
            self.emit_named(span, "POP_TOP", 0);
        }
        self.emit_jump(
            span,
            opcode::opcode("JUMP_FORWARD").expect("表里有"),
            failure,
        );
        Ok(())
    }

    /// **映射模式的判定**（task-37）。进入时栈顶是待测值；消费语义同序列模式 ✓。
    ///
    /// 形状照参照 3.14.4 实测：`MATCH_MAPPING; POP_JUMP_IF_FALSE; NOT_TAKEN; GET_LEN;
    /// LOAD_SMALL_INT n; COMPARE_OP 172(>=); POP_JUMP_IF_FALSE; NOT_TAKEN; LOAD_CONST <键元组>;
    /// MATCH_KEYS; COPY 1; POP_JUMP_IF_NONE; NOT_TAKEN; UNPACK_SEQUENCE n` ✓；`case {}` 只有
    /// `MATCH_MAPPING` ＋ 收尾 ✓。**与参照的差别**（如实登记）：同序列模式，`COPY 1` 保留主语 ✓。
    pub(crate) fn emit_mapping_pattern(
        &mut self,
        pattern: &Pattern,
        failure: usize,
        on_match: usize,
        consume_value: bool,
    ) -> Result<(), CompileError> {
        let Pattern::Mapping { items, span } = pattern else {
            unreachable!("只给映射模式调")
        };
        let span = *span;
        self.emit_named(span, "COPY", 1);
        self.emit_named(span, "MATCH_MAPPING", 0);
        let head_failure = self.new_label();
        self.emit_jump(
            span,
            opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"),
            head_failure,
        );
        self.emit_named(span, "NOT_TAKEN", 0);
        if !items.is_empty() {
            self.emit_named(span, "GET_LEN", 0);
            self.emit_small_length(span, items.len());
            self.emit_named(span, "COMPARE_OP", 172);
            self.emit_jump(
                span,
                opcode::opcode("POP_JUMP_IF_FALSE").expect("表里有"),
                head_failure,
            );
            self.emit_named(span, "NOT_TAKEN", 0);
            self.emit_mapping_keys(span, items)?;
            self.emit_named(span, "MATCH_KEYS", 0);
            self.emit_named(span, "COPY", 1);
            let keys_missing = self.new_label();
            self.emit_jump(
                span,
                opcode::opcode("POP_JUMP_IF_NONE").expect("表里有"),
                keys_missing,
            );
            self.emit_named(span, "NOT_TAKEN", 0);
            self.emit_indexed(span, "UNPACK_SEQUENCE", items.len());
            // 逐项判定值模式（栈：原值、副本、键元组、值… ✓）
            for (index, (_, value)) in items.iter().enumerate() {
                let remaining = items.len() - index - 1;
                let failed = self.new_label();
                let next = self.new_label();
                self.emit_subpattern_test(value, failed, next)?;
                self.emit_jump(
                    span,
                    opcode::opcode("JUMP_FORWARD").expect("表里有"),
                    next,
                );
                self.mark_label(failed);
                self.emit_pattern_failure_cleanup(span, remaining, false);
                self.emit_named(span, "POP_TOP", 0); // 键元组
                self.emit_named(span, "POP_TOP", 0); // 副本
                if consume_value {
                    self.emit_named(span, "POP_TOP", 0);
                }
                self.emit_jump(
                    span,
                    opcode::opcode("JUMP_FORWARD").expect("表里有"),
                    failure,
                );
                self.mark_label(next);
            }
            // 全部命中：收掉键元组与副本，然后直接去 `on_match`（**不能落进下面的清理块** ✗）
            self.emit_named(span, "POP_TOP", 0);
            self.emit_named(span, "POP_TOP", 0);
            if consume_value {
                self.emit_named(span, "POP_TOP", 0);
            }
            self.emit_jump(
                span,
                opcode::opcode("JUMP_FORWARD").expect("表里有"),
                on_match,
            );
            // `MATCH_KEYS` 缺键：栈 [原值, 副本, 键元组, None]
            self.mark_label(keys_missing);
            self.emit_named(span, "POP_TOP", 0);
            self.emit_named(span, "POP_TOP", 0);
            self.emit_named(span, "POP_TOP", 0);
            if consume_value {
                self.emit_named(span, "POP_TOP", 0);
            }
            self.emit_jump(
                span,
                opcode::opcode("JUMP_FORWARD").expect("表里有"),
                failure,
            );
        } else {
            // `case {}`：只剩副本
            self.emit_named(span, "POP_TOP", 0);
            if consume_value {
                self.emit_named(span, "POP_TOP", 0);
            }
            self.emit_jump(
                span,
                opcode::opcode("JUMP_FORWARD").expect("表里有"),
                on_match,
            );
        }
        // `MATCH_MAPPING`／长度失败：栈 [原值, 副本]
        self.mark_label(head_failure);
        self.emit_named(span, "POP_TOP", 0);
        if consume_value {
            self.emit_named(span, "POP_TOP", 0);
        }
        self.emit_jump(
            span,
            opcode::opcode("JUMP_FORWARD").expect("表里有"),
            failure,
        );
        Ok(())
    }

    /// **`for` 目标的一项**（第 289 轮）：名字 ⇒ 按作用域存 ✓；括号元组 ⇒ 先 `UNPACK_SEQUENCE 个数`
    /// （位点＝**那一层**的跨度 ✓，`dis` 实测）再递归 ✓。
    pub(crate) fn emit_for_target(&mut self, target: &ForTarget) -> Result<(), CompileError> {
        match target {
            ForTarget::Name(name, span) => {
                self.emit_store_name(*span, name);
            }
            ForTarget::Group(items, span) => {
                self.emit_unpack_for_targets(items, *span)?;
            }
            // 星号项本身只是"那一层解包时占一格"的标记 ✓ —— 真正存的是它包着的目标 ✓。
            ForTarget::Starred(inner, _) => self.emit_for_target(inner)?,
            // **属性目标** ✓（task-25 ✓）：`with cm as self.foo:` ⇒ 先求值对象、再 `STORE_ATTR`
            ForTarget::Attribute(object, name, span) => {
                self.emit_expression(object)?;
                let index = self.intern_name(name);
                self.emit_indexed(*span, "STORE_ATTR", index);
            }
            // **下标目标** ✓（task-25 ✓）：`with cm as a[0]:` ⇒ 对象、键、`STORE_SUBSCR`
            ForTarget::Subscript(object, key, span) => {
                self.emit_expression(object)?;
                self.emit_expression(key)?;
                self.emit_named(*span, "STORE_SUBSCR", 0);
            }
        }
        Ok(())
    }

    /// **一层 `for`／`with` 目标的解包＋逐项存**（task-25 ✓）：无星 ⇒ `UNPACK_SEQUENCE`；
    /// 有星 ⇒ `UNPACK_EX`（`before | after << 8`，只允许一个 `*` ✓，与元组赋值同一条编码口径 ✓）。
    /// 位点取**那一层目标**（整段）——与 `UNPACK_SEQUENCE` 既有口径一致 ✓。
    pub(crate) fn emit_unpack_for_targets(
        &mut self,
        targets: &[ForTarget],
        span: Span,
    ) -> Result<(), CompileError> {
        let starred: Vec<usize> = targets
            .iter()
            .enumerate()
            .filter(|(_, item)| matches!(item, ForTarget::Starred(..)))
            .map(|(index, _)| index)
            .collect();
        if starred.is_empty() {
            self.emit_indexed(span, "UNPACK_SEQUENCE", targets.len());
        } else {
            if starred.len() != 1 {
                // 参照原文（round 62）：多个星号目标 ⇒ SyntaxError ✓。
                return Err(CompileError::Syntax(
                    "multiple starred expressions in assignment".to_owned(),
                ));
            }
            let before = starred[0];
            let after = targets.len() - before - 1;
            let argument = (before | (after << 8)) as u16;
            if argument > 255 {
                self.emit_named(span, "EXTENDED_ARG", (argument >> 8) as u8);
            }
            self.emit_named(span, "UNPACK_EX", (argument & 0xFF) as u8);
        }
        for item in targets {
            self.emit_for_target(item)?;
        }
        Ok(())
    }

}
