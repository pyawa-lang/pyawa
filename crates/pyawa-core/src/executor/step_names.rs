// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `executor` 的 `step_names` 域：名字与全局（`LOAD_NAME`／`LOAD_GLOBAL` 一族）。
//!
//! 从 `execute` 的分派臂**原样搬来**；由 `executor.rs` 的分派按 opcode 组调用。

use crate::HotId;
use super::*;

pub(super) fn step_names<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, code: &CodeObject, oparg: usize, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
                "LOAD_COMMON_CONSTANT" => {
                    // `BC-57`＋`SPEC-bytecode.md`：oparg 索引**固定表**（实测 `dis._common_constants`：
                    // 0 `AssertionError`／1 `NotImplementedError`／2 `tuple`／3 `all`／4 `any`），
                    // **不是** `co_consts`／`co_names`。前三个是**类型对象**，后两个取 builtins 里的函数。
                    let value = match oparg {
                        0 => instance.type_value(
                            instance.hot_type(HotId::AssertionError)
                                .expect("AssertionError 在内建表里"),
                        ),
                        1 => instance.type_value(
                            instance.hot_type(HotId::NotImplementedError)
                                .expect("NotImplementedError 在内建表里"),
                        ),
                        2 => instance.type_value(
                            instance.hot_type(HotId::Tuple).expect("tuple 在内建表里"),
                        ),
                        3 | 4 => {
                            let name = if oparg == 3 { "all" } else { "any" };
                            match instance
                                .builtins()
                                .and_then(|builtins| lookup_in_mapping(instance, builtins, name))
                            {
                                Some(found) => {
                                    // SAFETY: found 由 builtins 持有，存活。
                                    unsafe { instance.incref_object(found.as_ptr()) };
                                    found
                                }
                                None => {
                                    return Err(raise_builtin(
                                        instance,
                                        "NameError",
                                        &format!("name '{name}' is not defined"),
                                    ))
                                }
                            }
                        }
                        _ => {
                            return Err(ExecError::Unsupported {
                                opcode: opcode_number,
                                what: "LOAD_COMMON_CONSTANT 的索引超出固定表（0…4）",
                            })
                        }
                    };
                    push(instance, frame.get(), value)?;
                    release(instance, value);
                }
                // **cell 族**（`BC-45`）：cell 是独立对象（`CellObject`），帧的 cell 槽存"哪个 cell"。
                // 类体那条路径（`__classdict__`）与将来的闭包都用它。
                "LOAD_NAME" => {
                    // 参照顺序：**局部（命名空间）→ 全局 → 内建**（`BC-57` 的注）。
                    let name = code
                        .name_at(oparg)
                        .ok_or(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "co_names 下标越界",
                        })?;
                    let namespace = frame.get().namespace().ok_or(ExecError::Unsupported {
                        opcode: opcode_number,
                        what: "LOAD_NAME 需要命名空间帧（模块／类体）",
                    })?;
                    let offset = frame.get().instruction_pointer();
                    let plan = code.quick_plan_ptr().map(|plan| unsafe { &*plan });
                    if let Some(plan) = plan {
                        if let Some(value) = crate::executor::quickening::name_read_hit(
                            instance, frame.get(), plan, offset, name,
                        ) {
                            push(instance, frame.get(), value)?;
                            return Ok(Step::Continue);
                        }
                    }
                    match lookup_in_mapping(instance, namespace, &name) {
                        Some(value) => {
                            if let Some(plan) = plan {
                                crate::executor::quickening::remember_name(
                                    instance, frame.get(), plan, offset, 3, name,
                                );
                            }
                            push(instance, frame.get(), value)?;
                        }
                        None => {
                            // 第二层：全局（类体帧的全局在 `PUSH_EXC_INFO` 之外的另一格上）
                            let globals = frame.get().globals();
                            let found = globals.and_then(|mapping| lookup_in_mapping(instance, mapping, &name));
                            match found.or_else(|| instance.builtins().and_then(|builtins| lookup_in_mapping(instance, builtins, &name))) {
                                Some(value) => push(instance, frame.get(), value)?,
                                None => {
                                    // 实测消息：`name 'Base' is not defined`（参照实现还会附"Did you mean"
                                    // 建议，那属于建议机制，已在差异清单 `DIV-6` 里登记）
                                    let message = format!("name '{name}' is not defined");
                                    return Err(raise_builtin(instance, "NameError", &message));
                                }
                            }
                        }
                    }
                }
                "LOAD_GLOBAL" => {
                    // `BC-57`：`LOAD_GLOBAL` 像 `LOAD_ATTR` 一样移位（**名字下标 ＝ `oparg >> 1`**），
                    // 低位是"调用前先压 `NULL`"（实测：`dis` 的 argrepr 显示 `+ NULL`）。
                    let name = code
                        .name_at(oparg >> 1)
                        .ok_or(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "co_names 下标越界",
                        })?;
                    // **低位那把 `NULL` 要压在"值之后"** ✓（第 156 轮抓到的真 bug ✓）：`CALL` 期望
                    //   `[可调用, NULL]`（NULL 在**上** ✓ —— 模块级的 `LOAD_NAME; PUSH_NULL` 就是这个形状，
                    //   一直能跑 ✓）；先前这里把 NULL 压在**值之前** ✗ ⇒ `CALL` 把 NULL 当可调用 ⇒
                    //   `TypeError: 'NULL' object is not callable` ✓（实测：**函数里调用任何内建都崩** ✗，
                    //   而 `return 5` 之类的非调用语句都好 ✓ ⇒ 夹具只比编译 ✗、语料又没覆盖 ⇒ 一直没暴露 ✗）。
                    // **W4b-2c**：CodeObject 级全局位置缓存（跨调用共享）；未命中再走 W3a。
                    let plan = code.quick_plan_ptr().map(|plan| unsafe { &*plan });
                    if let Some(plan) = plan {
                        if let Some(value) = crate::executor::quickening::global_load(
                            instance, frame.get(), code, plan, oparg >> 1,
                        ) {
                            push(instance, frame.get(), value)?;
                            if oparg & 1 != 0 {
                                push(instance, frame.get(), instance.singletons().null())?;
                            }
                            return Ok(Step::Continue);
                        }
                    }
                    // **W3a**：全局字典位置缓存（结构版本＋键位置；值替换仍读当前项）。
                    let offset = frame.get().instruction_pointer();
                    let cached = frame.get().shape_cache_entry(offset);
                    if cached.kind == 3 {
                        if let Some(mapping) = frame.get().effective_globals() {
                            if mapping.as_ptr() as usize == cached.mapping_address {
                                let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
                                if dict.version() == cached.mapping_version {
                                    if let Some((key, value)) = dict.entry(cached.position) {
                                        if instance.text_of(key) == Some(name) {
                                            push(instance, frame.get(), value)?;
                                            if oparg & 1 != 0 {
                                                push(instance, frame.get(), instance.singletons().null())?;
                                            }
                                            return Ok(Step::Continue);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    // 顺序：**全局 → 内建**（`LOAD_GLOBAL` 不看局部）
                    let mut found = None;
                    if let Some(mapping) = frame.get().effective_globals() {
                        found = lookup_in_mapping(instance, mapping, &name);
                        if found.is_some() {
                            if let Some(position) = instance.dict_position_by_name_public(mapping, &name) {
                                let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
                                frame.get().set_shape_cache_entry(offset, crate::frame::ShapeCacheEntry {
                                    kind: 3,
                                    mapping_address: mapping.as_ptr() as usize,
                                    mapping_version: dict.version(),
                                    position,
                                    ..Default::default()
                                });
                            }
                        }
                        // **全局映射的 `__missing__` 回退**（round 87，参照口径）：`eval(code, MyGlobals())`
                        // 里 `MyGlobals(dict)` 定义 `__missing__` ⇒ `LOAD_GLOBAL` 未命中时参照会调它 ✓
                        //（`test_dynamic.test_load_global_specialization_failure_keeps_oparg` 钉住 ✓）。
                        // 先前直接落到 builtins ⇒ `NameError` ✗。
                        if found.is_none() {
                            // **只对"非纯 dict"的全局映射查 `__missing__`**（round 88 性能修 ✗）：
                            // 纯 `dict` 没有 `__missing__` ✓ ⇒ 先前每次**内建名加载**都要走一趟属性通道
                            // （含异常吞掉）⇒ 全脚本变慢（实测 `test_collections` 60 s ⇒ 110 s ✗）。
                            // 类型不是 `dict` 才走这条路（`eval(code, MyGlobals())` 的子类 ✓）。
                            let mapping_type = instance.type_of(mapping);
                            let plain_dict = instance.hot_type(HotId::Dict)
                                .is_some_and(|dict| dict == mapping_type);
                            if !plain_dict {
                                if let Some(hook) = instance.type_lookup(mapping_type, "__missing__") {
                                    let key = instance.new_str(&name);
                                    // 未绑定函数：`self` 是全局映射本身 ✓（借用 ⇒ 调用方持有 ✓）。
                                    let outcome = crate::executor::call::call_callable(
                                        instance,
                                        hook,
                                        Some(mapping),
                                        vec![key],
                                        Vec::new(),
                                        0,
                                    );
                                    instance.release(key);
                                    found = Some(outcome?);
                                }
                            }
                        }
                    }
                    if found.is_none() {
                        found = instance
                            .builtins()
                            .and_then(|builtins| lookup_in_mapping(instance, builtins, &name));
                    }
                    match found {
                        Some(value) => {
                            push(instance, frame.get(), value)?;
                            if oparg & 1 != 0 {
                                let null = instance.singletons().null();
                                push(instance, frame.get(), null)?;
                            }
                        }
                        None => {
                            let message = format!("name '{name}' is not defined");
                            return Err(raise_builtin(instance, "NameError", &message));
                        }
                    }
                }
                "STORE_GLOBAL" => {
                    // `BC-57`：这两条**不移位**（名字下标就是 `oparg` 本身）
                    let name = code
                        .name_at(oparg)
                        .ok_or(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "co_names 下标越界",
                        })?;
                    let mapping = frame.get().effective_globals().ok_or(ExecError::Unsupported {
                        opcode: opcode_number,
                        what: "STORE_GLOBAL 需要全局映射（函数记着定义处的全局）",
                    })?;
                    let value = frame.get().pop(instance)?;
                    // **哈希索引写**（round 250 性能，A2-5）：先按名字摘旧项（哈希找），再 `insert_hashed`
                    // 增量维护索引（先前 `find_live_position` 线性扫＋`insert_raw` 让索引整体作废 ✗）。
                    if let Some((old_key, old_value)) = instance.dict_remove_by_name(mapping, name) {
                        release(instance, old_key);
                        release(instance, old_value);
                    }
                    let key = instance.new_str(name);
                    let hash = crate::executor::values::hash_text(name);
                    // SAFETY: mapping 由帧或函数持有，存活。
                    unsafe { &*mapping.as_ptr().cast::<DictObject>() }.insert_hashed(key, value, hash);
                }
                "DELETE_GLOBAL" => {
                    let name = code
                        .name_at(oparg)
                        .ok_or(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "co_names 下标越界",
                        })?;
                    let mapping = frame.get().effective_globals().ok_or(ExecError::Unsupported {
                        opcode: opcode_number,
                        what: "DELETE_GLOBAL 需要全局映射",
                    })?;
                    // **哈希索引删**（round 250 性能，A2-5）。
                    match instance.dict_remove_by_name(mapping, name) {
                        Some((old_key, old_value)) => {
                            release(instance, old_key);
                            release(instance, old_value);
                        }
                        None => {
                            let message = format!("name '{name}' is not defined");
                            return Err(raise_builtin(instance, "NameError", &message));
                        }
                    }
                }
                // **`CACHE`（编号 0）**（第 280 轮 ✓）：参照里它是**无操作填充** ✓（`opcode_metadata.rs`
                // 的 `("CACHE", 0)` ✓ —— 编译器用它做自适应特化的占位 ✓）；我们**未接线** ✗ ⇒ 一旦执行到
                // 就硬报 `指令 0 尚未接线` ✗（第 273 轮实测：装上类体映射协议后，`e_plain.py` 就卡在这条 ✗）。
                // 按参照语义**跳过** ✓。**证据**：该指令在册 ✓、参照语义为无操作 ✓、跳过后闸门保持全绿 ✓
                //（端到端效果要等 enum 那条链的映射协议一起装上才会显形 ✓ —— 本节如实标注 ✓）。
                "STORE_NAME" => {
                    let name = code
                        .name_at(oparg)
                        .ok_or(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "co_names 下标越界",
                        })?;
                    let namespace = frame.get().namespace().ok_or_else(|| ExecError::Unsupported {
                        opcode: opcode_number,
                        // **把"要存的名字"报出来**（第 339 轮）：先前只有一句"需要命名空间帧" ✗ ⇒
                        // 上限榜上那一族（76 个模块 ✓）完全看不出**是哪个构造**把它带进来的 ✓。
                        // **再把"是哪一段源码"报出来**（第 341 轮）：光有名字还不够 ✓ —— 实测
                        // `functools` 这条报的名字是 `_dict`，而上游源码里**根本没有**这个标识符 ✗
                        // ⇒ 必须指出**位点**才能定位（`co_positions()` 的
                        // `(行起, 行止, 列起, 列止)` ✓）。
                        what: Box::leak({
                            let frame_ref = frame.get();
                            // `code` 就是本 arm 开头那一份（`co_names` 也是从它取的 ✓）。
                            let position = code
                                .positions()
                                .get(frame_ref.instruction_pointer().saturating_sub(1))
                                .copied();
                            format!(
                                "STORE_NAME 需要命名空间帧（模块／类体）；名字 `{name}`；位点 {position:?}；\
                                 所在代码对象 `{}`",
                                code.qualname()
                            )
                            .into_boxed_str()
                        }),
                    })?;
                    let value = frame.get().pop(instance)?;
                    let offset = frame.get().instruction_pointer();
                    let plan = code.quick_plan_ptr().map(|plan| unsafe { &*plan });
                    if let Some(plan) = plan {
                        if crate::executor::quickening::name_write_hit(
                            instance, frame.get(), plan, offset, name, value,
                        ) {
                            return Ok(Step::Continue);
                        }
                    }
                    // SAFETY: namespace 由帧持有，存活。
                    // **映射协议**（第 506 轮真 bug 修 ✗）：命名空间的类型若**自带** `__setitem__`
                    //（不是从 `dict` 继承的那份 ✓，典型 `Lib/enum.py` 的 `_EnumDict` ✓），
                    // 存名就必须走它 ✓ —— 参照里类体／模块存名是 `PyObject_SetItem` ✓。
                    // 先前无条件 `insert_raw` 直接改 `DictObject` 载荷 ✗ ⇒ 覆盖版 `__setitem__` 永不触发 ✗
                    // ⇒ `enum` 收不到成员（`TypeError: 'NoneType' object is not iterable` ✓）⇒ 整包 `unittest` 进不来 ✓。
                    // 依据：`NEXT.md`（R2 闸门）＋ `PYAWA_NS_DEBUG` 探针（类体赋值从不打 `setitem`）。
                    let ns_type = unsafe { namespace.as_ref() }.ty();
                    let dict_setitem = instance.type_lookup(instance.hot_type(HotId::Dict).expect("dict 已登记"), "__setitem__");
                    let overrides_setitem = instance
                        .type_lookup(ns_type, "__setitem__")
                        .is_some_and(|found| Some(found) != dict_setitem);
                    if overrides_setitem {
                        let key = instance.new_str(&name);
                        // `call_dunder_method` 内部会给实参**新增**一份 ✓ ⇒ 这两份由我们自己交还 ✓。
                        let outcome = crate::executor::call::call_dunder_method(
                            instance,
                            namespace,
                            "__setitem__",
                            &[key, value],
                        );
                        release(instance, key);
                        release(instance, value);
                        outcome?;
                    } else {
                        // **哈希索引写**（round 250 性能，A2-5）：摘旧项＋增量插入 ✓。
                        if let Some((old_key, old_value)) = instance.dict_remove_by_name(namespace, name) {
                            release(instance, old_key);
                            release(instance, old_value);
                        }
                        let key = instance.new_str(name);
                        let hash = crate::executor::values::hash_text(name);
                        // SAFETY: namespace 由帧持有，存活。
                        unsafe { &*namespace.as_ptr().cast::<DictObject>() }
                            .insert_hashed(key, value, hash);
                        if let Some(plan) = plan {
                            crate::executor::quickening::remember_name(
                                instance, frame.get(), plan, offset, 4, name,
                            );
                        }
                    }
                }
                "DELETE_NAME" => {
                    let name = code
                        .name_at(oparg)
                        .ok_or(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "co_names 下标越界",
                        })?;
                    let namespace = frame.get().namespace().ok_or(ExecError::Unsupported {
                        opcode: opcode_number,
                        what: "DELETE_NAME 需要命名空间帧（模块／类体）",
                    })?;
                    // **哈希索引删**（round 250 性能，A2-5）。
                    match instance.dict_remove_by_name(namespace, name) {
                        Some((old_key, old_value)) => {
                            release(instance, old_key);
                            release(instance, old_value);
                        }
                        None => {
                            let message = format!("name '{name}' is not defined");
                            return Err(raise_builtin(instance, "NameError", &message));
                        }
                    }
                }
        _ => unreachable!("step_names 只接收本族的 opcode"),
    }
    Ok(Step::Continue)
}
