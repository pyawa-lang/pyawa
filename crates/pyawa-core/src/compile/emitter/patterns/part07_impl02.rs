// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Emitter {
    /// **一层元组解包目标的发射**（第 405 轮，`Statement::AssignTuple` 那一条的递归助手）：
    /// - `emit_unpack` 为假 ⇒ 只存（等长窥孔：值已按目标序压好 ✓）；
    /// - 否则发 `UNPACK_SEQUENCE <个数>`／`UNPACK_EX`（位点＝这一层的跨度 ✓）；
    /// - 每项按形态存：名字（含 cell／全局那几支 ✓）／属性／下标／**再一层括号元组**（递归 ✓）。
    ///
    /// 嵌套口径照参照 `dis` 实测：`a, (b, c) = x` ⇒ `UNPACK 2`＋`STORE a`＋`UNPACK 2`＋`STORE b`＋
    /// `STORE c`（函数里两个名字打成 `STORE_FAST_STORE_FAST` ✓，**每一层**都这么融 ✓）。
    pub(crate) fn emit_unpack_assign(
        &mut self,
        targets: &[(Expression, bool)],
        target_span: Span,
        emit_unpack: bool,
    ) -> Result<(), CompileError> {
        let starred: Vec<usize> = targets
            .iter()
            .enumerate()
            .filter(|(_, (_, star))| *star)
            .map(|(index, _)| index)
            .collect();
        if emit_unpack {
            if starred.is_empty() {
                let count = targets.len();
                if count > 255 {
                    return Err(CompileError::Unsupported(
                        "元组解包目标多于 255 个：`EXTENDED_ARG` 随后补（如实报未接线 ✓）".to_owned(),
                    ));
                }
                self.emit_indexed(target_span, "UNPACK_SEQUENCE", count);
            } else {
                if starred.len() != 1 {
                    // 参照原文（round 62）：多个星号目标 ⇒ SyntaxError ✓。
                    return Err(CompileError::Syntax(
                        "multiple starred expressions in assignment".to_owned(),
                    ));
                }
                let before = starred[0];
                let after = targets.len() - before - 1;
                // 参照上限（round 63）：星号**前**的表达式数 > 255 ⇒
                // `SyntaxError: too many expressions in star-unpacking assignment`（test_unpack_ex ✓）。
                if before > 255 {
                    return Err(CompileError::Syntax(
                        "too many expressions in star-unpacking assignment".to_owned(),
                    ));
                }
                let argument = (before | (after << 8)) as u16;
                if argument > 255 {
                    self.emit_named(target_span, "EXTENDED_ARG", (argument >> 8) as u8);
                }
                self.emit_named(target_span, "UNPACK_EX", (argument & 0xFF) as u8);
            }
        }
        // **超指令融合**（实测，与推导式的元组目标同一条口径 ✓）：函数内**相邻两个**局部
        //   名字目标 ⇒ 合成 `STORE_FAST_STORE_FAST`，arg ＝ `(slot0 << 4) | slot1`，
        //   位点＝**首个目标**的跨度 ✓（`STORE_FAST k, v` ⇒ `(14,15)` ✓）。
        //   **按对融**（第 405 轮推广 ✓）：`a, b, c, d = x` 参照发两条融合 ＋ ……；
        //   **带 `*` 的也融** ✓（`a, *b = x` ⇒ `UNPACK_EX` ＋ `STORE_FAST_STORE_FAST` ✓，实测）。
        //   槽号要 4 位装得下（≤ 15 ✓），否则退回两条 `STORE_FAST` ✓。
        //   **cell／free 目标不能融** ✗（task-25 ② 真 bug 修 ✓）：形参 cell 的
        //   localsplus 槽里放的是 **cell 对象** ⇒ `STORE_FAST` 会把 cell 打掉 ✗
        //   （参照对 `argname, cls = …`（`cls` 是形参 cell ✓）发
        //   `STORE_FAST argname; STORE_DEREF cls` 两条 ✓）。
        let mut fused_arguments: Vec<Option<u8>> = vec![None; targets.len()];
        let mut fused_second: Vec<bool> = vec![false; targets.len()];
        if self.kind == ScopeKind::Function {
            let mut pair_start = 0usize;
            while pair_start + 1 < targets.len() {
                let fusable = match (&targets[pair_start].0, &targets[pair_start + 1].0) {
                    (Expression::Name(first, _), Expression::Name(second, _)) => {
                        self.unit.varnames.iter().any(|item| item == first)
                            && self.unit.varnames.iter().any(|item| item == second)
                            && self.deref_slot(first).is_none()
                            && self.deref_slot(second).is_none()
                            && {
                                let first_slot = self.slot_of(first);
                                let second_slot = self.slot_of(second);
                                if first_slot <= 15 && second_slot <= 15 {
                                    fused_arguments[pair_start] =
                                        Some(((first_slot << 4) | second_slot) as u8);
                                    fused_second[pair_start + 1] = true;
                                    true
                                } else {
                                    false
                                }
                            }
                    }
                    _ => false,
                };
                let _ = fusable;
                pair_start += 2;
            }
        }
        for (index, (target, _)) in targets.iter().enumerate() {
            let target_span = target.span();
            match target {
                Expression::Name(name, name_span) => {
                    if let Some(argument) = fused_arguments[index] {
                        self.emit_at(
                            *name_span,
                            opcode::opcode("STORE_FAST_STORE_FAST")
                                .expect("STORE_FAST_STORE_FAST 在表里"),
                            argument,
                        );
                        continue;
                    }
                    if fused_second[index] {
                        // 融合已在首个目标处发出 ⇒ 第二个跳过 ✓
                        continue;
                    }
                    // **cell／free 名 ⇒ `STORE_DEREF`** ✓（与链式赋值那条同口径 ✓）：
                    // 形参 cell 的 localsplus 槽里是 cell 对象 ⇒ `STORE_FAST` 会打掉它 ✗。
                    if let Some(slot) = self.deref_slot(name) {
                        self.emit_indexed(*name_span, "STORE_DEREF", slot);
                    } else if self.kind == ScopeKind::Function
                        && self.unit.varnames.iter().any(|item| item == name)
                    {
                        let slot = self.slot_of(name);
                        self.emit_indexed(*name_span, "STORE_FAST", slot);
                    } else {
                        self.emit_store_name(*name_span, name);
                    }
                }
                Expression::Subscript(object, key, _) => {
                    // **切片赋值**（第 175 轮，照实测 ✓）：两段 ⇒ `STORE_SLICE` ✓（**没有**
                    //   `BUILD_SLICE` ✓）；三段 ⇒ `BUILD_SLICE 3` ＋ `STORE_SUBSCR` ✓
                    match &**key {
                        Expression::SliceLiteral {
                            lower,
                            upper,
                            step: None,
                            span: slice_span,
                        } => {
                            self.emit_expression(object)?;
                            self.emit_optional(key, lower)?;
                            self.emit_optional(key, upper)?;
                            self.emit_named(*slice_span, "STORE_SLICE", 0);
                        }
                        Expression::SliceLiteral {
                            lower,
                            upper,
                            step: Some(step),
                            span: slice_span,
                        } => {
                            self.emit_expression(object)?;
                            self.emit_optional(key, lower)?;
                            self.emit_optional(key, upper)?;
                            self.emit_expression(step)?;
                            self.emit_named(*slice_span, "BUILD_SLICE", 3);
                            self.emit_named(target_span, "STORE_SUBSCR", 0);
                        }
                        _ => {
                            self.emit_expression(object)?;
                            self.emit_expression(key)?;
                            self.emit_named(target_span, "STORE_SUBSCR", 0);
                        }
                    }
                }
                Expression::Attribute(object, name, _) => {
                    self.emit_expression(object)?;
                    let index = self.intern_name(name);
                    self.emit_indexed(target_span, "STORE_ATTR", index);
                }
                // **再一层括号／方括号元组**（第 405 轮）：那一层的 `*` 拆成星标记后递归 ✓
                Expression::List(items, group_span) => {
                    let inner: Vec<(Expression, bool)> = items
                        .iter()
                        .map(|item| match item {
                            Expression::Starred(inner, _) => ((**inner).clone(), true),
                            other => (other.clone(), false),
                        })
                        .collect();
                    self.emit_unpack_assign(&inner, *group_span, true)?;
                }
                Expression::TupleLiteral(items, group_span) => {
                    // **`(*x)` 这种"括号里只有一个星号项"不是合法目标** ✓（round 62；参照原文
                    // `cannot use starred expression here`）。注意：**方括号那一支不算** ✓
                    // —— `[*a] = …`／`[*[*a]] = …` 是合法目标（`test_unpack_ex` 实测 ✓）。
                    // **如实说** ✗：AST 丢了"括号里有没有尾随逗号"的信息 ⇒ `(*a,) = …`（参照合法）
                    // 这里也会报错；用例集里没有这种形态，随后补（记在台账 ✓）。
                    if items.len() == 1 && matches!(items[0], Expression::Starred(..)) {
                        return Err(CompileError::Syntax(
                            "cannot use starred expression here".to_owned(),
                        ));
                    }
                    let inner: Vec<(Expression, bool)> = items
                        .iter()
                        .map(|item| match item {
                            Expression::Starred(inner, _) => ((**inner).clone(), true),
                            other => (other.clone(), false),
                        })
                        .collect();
                    self.emit_unpack_assign(&inner, *group_span, true)?;
                }
                // **嵌套位置的星号项**（round 62）：参照报 `cannot use starred expression here` ✓。
                Expression::Starred(..) => {
                    return Err(CompileError::Syntax(
                        "cannot use starred expression here".to_owned(),
                    ))
                }
                _ => {
                    return Err(CompileError::Unsupported(
                        "元组解包只接线了名字／属性／下标／嵌套元组四种目标（其余如实报未接线 ✓）"
                            .to_owned(),
                    ));
                }
            }
        }
        Ok(())
    }

    /// 推导式里**一个名字目标**的存储（第 405 轮从原来的 `match` 里抽出来 ✓）：
    /// 能与"紧接着的那次读取"打成 `STORE_FAST_LOAD_FAST` 就打 ✓（两个槽都要装进 4 位 ✓）。
    pub(crate) fn emit_comprehension_store_name(
        &mut self,
        _name: &str,
        span: Span,
        element: &Expression,
        generators: &[Generator],
        index: usize,
        slots: &[usize],
        slot_index: &mut usize,
    ) {
        let slot = slots[*slot_index];
        *slot_index += 1;
        if let Some(next_slot) = self
            .next_read_slot(element, generators, index)
            .filter(|next_slot| slot < 16 && *next_slot < 16)
        {
            self.emit_at(
                span,
                opcode::opcode("STORE_FAST_LOAD_FAST").expect("STORE_FAST_LOAD_FAST 在表里"),
                ((slot << 4) | next_slot) as u8,
            );
            self.pending_fused_load = Some(next_slot);
        } else {
            self.emit_indexed(span, "STORE_FAST", slot);
        }
    }

    /// 推导式里**一层组目标**（`(k, v)`／`[off]`／裸 `a, b`，可再嵌 ✓）的存储：
    /// 先 `UNPACK_SEQUENCE <这一层的项数>`（位点＝这一层的跨度 ✓），
    /// 全是名字 ⇒ 每两项一条 `STORE_FAST_STORE_FAST`（参照口径 ✓）；
    /// 含嵌套组 ⇒ 逐项递归 ✓。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn emit_comprehension_target_group(
        &mut self,
        items: &[ComprehensionTarget],
        group_span: Span,
        element: &Expression,
        generators: &[Generator],
        index: usize,
        slots: &[usize],
        slot_index: &mut usize,
        scaffold: Span,
    ) -> Result<(), CompileError> {
        // **含星号项的层**（task-59 ✓）：`UNPACK_EX (前 | 后 << 8)`（参照 `dis` 实测：
        // `for id, *_ in …` ⇒ `UNPACK_EX 1; STORE_FAST_STORE_FAST (id, _)` ✓）；
        // 不含星号仍是 `UNPACK_SEQUENCE <项数>`（旧路径零变化 ✓）。
        match items
            .iter()
            .position(|item| matches!(item, ComprehensionTarget::Starred(..)))
        {
            Some(star_index) => {
                let after = items.len() - star_index - 1;
                self.emit_indexed(
                    group_span,
                    "UNPACK_EX",
                    star_index | (after << 8),
                );
            }
            None => self.emit_indexed(group_span, "UNPACK_SEQUENCE", items.len()),
        }
        // **单名字组**（`[off]`）：照参照"存完紧接着读"能融成 `STORE_FAST_LOAD_FAST` ✓
        //（`[off for [off] in …]` 实测 ⇒ `UNPACK_SEQUENCE 1; STORE_FAST_LOAD_FAST (off, off)` ✓）。
        if items.len() == 1 {
            if let ComprehensionTarget::Name(name, span) = &items[0] {
                self.emit_comprehension_store_name(
                    name, *span, element, generators, index, slots, slot_index,
                );
                return Ok(());
            }
        }
        // **全名字层**（含"星号包名字"项，task-59）：星号那格和普通名字一样占一个槽 ✓，
        // 参照对 `id, *_` 就是 `UNPACK_EX 1; STORE_FAST_STORE_FAST (id, _)` ✓（融合照旧）。
        let simple_name_item = |item: &ComprehensionTarget| match item {
            ComprehensionTarget::Name(..) => true,
            ComprehensionTarget::Starred(inner, _) => {
                matches!(**inner, ComprehensionTarget::Name(..))
            }
            _ => false,
        };
        if items.iter().all(simple_name_item) {
            let first_span = items
                .first()
                .map(comprehension_target_span_of)
                .unwrap_or(scaffold);
            let mut item_slots: Vec<usize> = Vec::with_capacity(items.len());
            for _ in items {
                item_slots.push(slots[*slot_index]);
                *slot_index += 1;
            }
            let mut store_index = 0usize;
            while store_index + 1 < item_slots.len() {
                let (high, low) = (item_slots[store_index], item_slots[store_index + 1]);
                if high < 16 && low < 16 {
                    self.emit_at(
                        first_span,
                        opcode::opcode("STORE_FAST_STORE_FAST")
                            .expect("STORE_FAST_STORE_FAST 在表里"),
                        ((high << 4) | low) as u8,
                    );
                } else {
                    self.emit_indexed(first_span, "STORE_FAST", high);
                    self.emit_indexed(first_span, "STORE_FAST", low);
                }
                store_index += 2;
            }
            if store_index < item_slots.len() {
                self.emit_indexed(first_span, "STORE_FAST", item_slots[store_index]);
            }
            return Ok(());
        }
        // **含嵌套组的层**：名字项**只存不融** ✗ —— 融合会把"元素读"提前塞进存目标中间，
        // 而这一层后面还有 `UNPACK_SEQUENCE` 要弹栈顶（栈序就错了 ✓）；嵌套组自己递归 ✓。
        for item in items {
            match item {
                ComprehensionTarget::Name(_, span) => {
                    let slot = slots[*slot_index];
                    *slot_index += 1;
                    self.emit_indexed(*span, "STORE_FAST", slot);
                }
                ComprehensionTarget::Group(inner, inner_span) => {
                    self.emit_comprehension_target_group(
                        inner,
                        *inner_span,
                        element,
                        generators,
                        index,
                        slots,
                        slot_index,
                        scaffold,
                    )?;
                }
                // **属性／下标目标**（task-45 ✓）：栈顶是这一格的值 ⇒ 对象（＋键）求值后存 ✓。
                ComprehensionTarget::Attribute(object, name, span) => {
                    self.emit_expression(object)?;
                    let name_index = self.intern_name(name);
                    self.emit_indexed(*span, "STORE_ATTR", name_index);
                }
                ComprehensionTarget::Subscript(object, key, span) => {
                    self.emit_expression(object)?;
                    self.emit_expression(key)?;
                    self.emit_named(*span, "STORE_SUBSCR", 0);
                }
                // **星号项**（task-59 ✓）：栈顶就是它绑定的值（list）⇒ 存内层目标 ✓
                //（内层是名字／嵌套组都认；属性／下标目标罕见，如实报未接线 ✓）。
                ComprehensionTarget::Starred(inner, span) => match &**inner {
                    ComprehensionTarget::Name(_, _) => {
                        let slot = slots[*slot_index];
                        *slot_index += 1;
                        self.emit_indexed(*span, "STORE_FAST", slot);
                    }
                    ComprehensionTarget::Group(inner_items, inner_span) => {
                        self.emit_comprehension_target_group(
                            inner_items,
                            *inner_span,
                            element,
                            generators,
                            index,
                            slots,
                            slot_index,
                            scaffold,
                        )?;
                    }
                    other => {
                        return Err(CompileError::Unsupported(format!(
                            "推导式星号目标的这个内层形态尚未接线：{other:?}"
                        )))
                    }
                },
            }
        }
        Ok(())
    }

}
