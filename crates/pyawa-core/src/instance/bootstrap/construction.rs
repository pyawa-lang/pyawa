// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Instance {
    pub fn new() -> Self {
        let this = Self {
            bytes_allocated: Cell::new(0),
            memory_limit: Cell::new(0),
            memory_hit: Cell::new(false),
            memory_ceiling: Cell::new(0),
            current_frame: core::cell::Cell::new(None),
            type_version: core::cell::Cell::new(0),
            jit_entry: core::cell::Cell::new(None),
            jit_region_entry: core::cell::Cell::new(None),
            current_function: core::cell::Cell::new(None),
            jit_self_runner: core::cell::Cell::new(None),
            pending_function: core::cell::Cell::new(None),
            jit_recursion_enabled: core::cell::Cell::new(true),
            jit_owned_objects: core::cell::RefCell::new(Vec::new()),
            object_ops: RefCell::new(crate::fast_hash::FastMap::default()),
            host_awaiting: RefCell::new(crate::fast_hash::FastMap::default()),
            not_implemented_singleton: core::cell::Cell::new(None),
            python_finalized: RefCell::new(crate::fast_hash::FastSet::default()),
            ast_parser: core::cell::Cell::new(None),
            text_signatures: RefCell::new(std::collections::HashMap::new()),
            builtin_function_modules: RefCell::new(std::collections::HashMap::new()),
            type_text_signatures: RefCell::new(std::collections::HashMap::new()),
            getattribute_dispatching: Cell::new(false),
            trace_dispatching: Cell::new(false),
            raised_ledger: RefCell::new(crate::error_ledger::RaisedLedger::new()),
            traceback_created: Cell::new(0),
            traceback_freed: Cell::new(0),
            global_trace: RefCell::new(None),
            global_profile: RefCell::new(None),
            user_types: RefCell::new(Vec::new()),
            user_type_set: RefCell::new(crate::fast_hash::FastSet::default()),
            retired_types: RefCell::new(crate::fast_hash::FastSet::default()),
            types_by_name: RefCell::new(std::collections::HashMap::new()),
            types_missing: RefCell::new((0, std::collections::HashSet::new())),
            types_generation: Cell::new(0),
            hot_type_slots: core::array::from_fn(|_| Cell::new(None)),
            hot_types_generation: Cell::new(usize::MAX),
            next_type_id: Cell::new(0),
            iterable_source_kinds: RefCell::new(crate::fast_hash::FastMap::default()),
            type_slots: RefCell::new(crate::fast_hash::FastMap::default()),
            user_instances: RefCell::new(crate::fast_hash::FastMap::default()),
            mappingproxy_live: RefCell::new(crate::fast_hash::FastMap::default()),
            mappingproxy_sources: RefCell::new(crate::fast_hash::FastMap::default()),
            live: RefCell::new(crate::fast_hash::FastSet::default()),
            watch: Cell::new(0),
            freed_sites: RefCell::new(std::collections::HashMap::new()),
            zombie_trace: Cell::new(flag("PYAWA_ZOMBIE_TRACE")),
            weakrefs: RefCell::new(crate::fast_hash::FastMap::default()),
            isinstance_cache: RefCell::new(crate::fast_hash::FastMap::default()),
            pending_weakref_callbacks: RefCell::new(Vec::new()),
            quarantine: RefCell::new(Vec::new()),
            types: RefCell::new(Vec::new()),
            metatype: Cell::new(None),
            capabilities: RefCell::new([CapabilityEntry::default(); pyawa_capabilities::DOMAIN_COUNT]),
            capability_table: RefCell::new(super::capability_table::CapabilityTable::new()),
            path_cwd: RefCell::new(None),
            modules: RefCell::new(None),
            singletons: OnceCell::new(),
            current_globals: Cell::new(None),
            exception_state: RefCell::new(Vec::new()),
            exception_sites: RefCell::new(std::collections::HashMap::new()),
            exception_state_sites: RefCell::new(Vec::new()),
            build_class: Cell::new(None),
            pending_exception: Cell::new(None),
            builtins: Cell::new(None),
            platform_constants: RefCell::new(Vec::new()),
            int_max_str_digits: Cell::new(INT_MAX_STR_DIGITS_DEFAULT),
            pending: RefCell::new(Vec::new()),
            draining: Cell::new(false),
            gc_debug: Cell::new(0),
            tuple_pool: RefCell::new(Vec::new()),
            int_pool: RefCell::new(Vec::new()),
            frame_pool: RefCell::new(Vec::new()),
            diag_bits: Cell::new(crate::diag::release_diag_bits()),
            releasing: Cell::new(0),
            gc_deferred: Cell::new(false),
            type_dunders: RefCell::new(crate::fast_hash::FastMap::default()),
            gc_head: Cell::new(ptr::null_mut()),
            gc_count: Cell::new(0),
            call_depth: Cell::new(0),
            native_execute_depth: Cell::new(0),
            // **原生递归预算（`D1`，round 289）**：默认 `MAX_NATIVE_DEPTH=64`；宿主可用
            // `PYAWA_NATIVE_DEPTH` 声明自己的栈预算（CLI 512 MiB 线程／对拍 64 MiB 线程声明 1000）。
            // 夹到 [1, `MAX_SAFE_RECURSION_LIMIT`]，有效值再与 `recursion_limit` 取小。
            native_depth_limit: Cell::new(
                std::env::var("PYAWA_NATIVE_DEPTH")
                    .ok()
                    .and_then(|value| value.parse::<usize>().ok())
                    .filter(|value| *value >= 1)
                    .map(|value| value.min(crate::instance::MAX_SAFE_RECURSION_LIMIT))
                    .unwrap_or(crate::instance::MAX_NATIVE_DEPTH),
            ),
            // **默认深度上限的环境覆盖**（round 112）：本层上限低是因为每层 Python 调用吃不少
            // **原生栈** ✓ —— 宿主（`pyawa` CLI）可以给执行线程开大栈并用
            // `PYAWA_RECURSION_LIMIT` 提高上限 ✓（`pprint` 一族正常嵌套就要 30+ 层 ✓）；
            // 不设该变量时仍是保守的 `MAX_CALL_DEPTH` ✓（cargo 测试的线程栈小，保持原状 ✓）。
            // **环境覆盖**（round 114）：CLI 在自己的**大栈线程**里把默认上限提到 160 ✓
            // （`pprint` 的 20 层嵌套在 64 下会 RecursionError ✗；深容器 `repr` 的 200 层守卫仍
            // 会先于上限触发 ✓ —— `repr_loop_crash_shapes` 钉住 ✓）；`cargo test` 的进程内夹具
            // 不设这个变量 ⇒ 仍用保守的 `MAX_CALL_DEPTH` ✓。
            recursion_limit: Cell::new(
                std::env::var("PYAWA_RECURSION_LIMIT")
                    .ok()
                    .and_then(|value| value.parse::<usize>().ok())
                    .filter(|value| *value >= 1)
                    .unwrap_or(crate::instance::MAX_CALL_DEPTH),
            ),
            gc_threshold: Cell::new(DEFAULT_GC_THRESHOLD),
            gc_alloc_count: Cell::new(0),
            gc_next_collect: Cell::new(crate::instance::DEFAULT_GC_THRESHOLD.0),
            gc_step_scale: Cell::new(1),
            gc_collections: Cell::new(0),
            gc_frozen: RefCell::new(crate::fast_hash::FastSet::default()),
            gc_running: Cell::new(false),
            gc_explicit: Cell::new(false),
            gc_skip_reclaim: Cell::new(false),
            gc_young_mark: Cell::new(core::ptr::null_mut()),
            gc_auto_ticks: Cell::new(0),
            gc_force_full: Cell::new(false),
            repr_guard: RefCell::new(Vec::new()),
            interrupted: core::sync::atomic::AtomicBool::new(false),
        };

        // 元类型自指：类型对象的类型就是它自己（与 CPython 的 `PyType_Type` 同理）。
        // 此处 `ty` 先落在 `NonNull::dangling()` 上，写完自指后立即成为正常类型对象。
        let metatype = this.alloc_type_raw(
            "type",
            core::mem::size_of::<TypeObject>(),
            // **注意** ✗（第 240 轮查证后**保留原样** ✓）：类型对象由 `alloc_type_raw` 用
            // **`Box::leak(Box::new(TypeObject))`** 分配 ✓ ⇒ 释放就该走宏生成的 `Box::from_raw` ✓
            //（**同一 layout** ✓）。我一度把它改成按 `instance_size` 释放 ✗ ⇒ 反而**制造**了不一致 ✗。
            // 结论 ✓：**这对本来就是对的** ✓ —— tcache 那条另有其因 ✓，继续查 ✓。
            Slots::new(TypeObject::dealloc)
                .with_repr(crate::builtin_objects::type_repr)
                .with_call(crate::builtin_objects::type_call)
                // **类型对象自己的遍历** ✓（第 198 轮**真 bug 修复** ✗：先前元类型**没有** T/C ⇒
                // 类型的**命名空间字典**不被遍历 ⇒ 只在类体里被引用的函数／类被判不可达 ⇒ 被 `free` ✗
                // ⇒ 活对象的内存被后续分配重写 ⇒ glibc 迟到地报 `corrupted double-linked list` ✗）。
                .with_traverse(crate::type_object::type_traverse)
                .with_clear(crate::type_object::type_clear),
        );
        // SAFETY: metatype 刚分配、尚未交给任何其他代码；写入自指后它才被引用。
        unsafe { metatype.as_ref().header.set_ty(metatype) };
        // **元类型恒有"实例字典"位**（round 228 真 bug 修 ✗）：类型对象（`type` 及其子类的实例）
        // 的"实例字典"就是 `TypeObject.dict`（命名空间 ✓，`instance_attributes` 走它 ✓）⇒ 这一位
        // 必须**一开始就置** ✓。先前没有 ✗，只是靠"某条路径碰巧先调了 `type_namespace`（它顺手置位）"
        // 才正常；round 227 装 `type.__call__` 时 `set_type_attribute` **先**把 `type` 的命名空间
        // 惰性建出来（那条路不置位 ✗）⇒ 后续所有"类型对象的实例字典"判断失败 ✗ ⇒ 类属性删除
        // （dataclass 的 `delattr(cls, field)`）报 `'type' object has no attribute 'x'` ✗
        // ⇒ `import unittest` 红 ✓（`Callable` 检查也需要 `type.__dict__['__call__']` ✓）。
        unsafe { metatype.as_ref() }.mark_external_instance_dict();
        this.metatype.set(Some(metatype));

        this.bootstrap_builtin_types();
        this
    }

    /// 内建名字空间（**借用**；没装就是 `None`）。
    pub fn builtins(&self) -> Option<NonNull<Header>> {
        self.builtins.get()
    }

    /// 模块表（**借用**）。
    pub fn modules(&self) -> Option<NonNull<Header>> {
        *self.modules.borrow()
    }

    /// 元类型：类型对象自身的类型。
    pub fn metatype(&self) -> NonNull<TypeObject> {
        self.metatype
            .get()
            .expect("元类型在 Instance::new 中引导，必然存在")
    }

    /// **`LOAD_BUILD_CLASS`** 压的那个内建（`__build_class__`；**借用**）。
    ///
    /// 参照实现从 `builtins` 取它；Pyawa 还没有 `builtins` 模块（`P3-14`），故先按实例存一个。
    pub fn build_class(&self) -> Option<NonNull<Header>> {
        self.build_class.get()
    }

    /// 某个域的**不透明实现指针**（`AB-32`：本层只存不解释）。
    pub fn capability(&self, domain: usize) -> Option<*const core::ffi::c_void> {
        let slots = self.capabilities.borrow();
        let slot = slots.get(domain)?;
        (!slot.implementation.is_null()).then_some(slot.implementation)
    }

    /// **`BC-4`**：造一份与 `code` 同内容、但 `co_qualname` 换掉的 **code 副本**（**新引用**）。
    ///
    /// 用途：参照实现里方法的 `co_qualname`（`C.m`）是**编译器**写死的；本层编译器还没有类体，
    /// 所以由**类创建钩子**在建类时把 `m` 改成 `C.m`——那时就得换一份 code（原 code 可能与别处共享，
    /// 不能就地改）。常量表**逐项新增引用**（新 code 自己持有一份）。
    pub fn code_with_qualname(
        &self,
        code: &crate::CodeObject,
        qualname: String,
    ) -> NonNull<Header> {
        let code_type = self.hot_type(HotId::CodeObject)
            .expect("CodeObject 在引导期已登记");
        let mut names = Vec::new();
        let mut index = 0usize;
        while let Some(name) = code.name_at(index) {
            names.push(name.to_owned());
            index += 1;
        }
        let varnames: Vec<String> = (0..code.nlocals())
            .filter_map(|slot| code.varname(slot).map(str::to_owned))
            .collect();
        let mut consts = Vec::with_capacity(code.const_count());
        for position in 0..code.const_count() {
            if let Some(constant) = code.constant(position) {
                // 新 code 的常量表要自己那份引用（它的 clear／dealloc 会释放）
                // SAFETY: 常量由原 code 持有，存活。
                unsafe { self.incref_object(constant.as_ptr()) };
                consts.push(Some(constant));
            } else {
                consts.push(None);
            }
        }
        self.alloc(crate::CodeObject::new(
            code_type,
            code.name(),
            qualname,
            code.filename().to_owned(),
            code.firstlineno(),
            code.stacksize(),
            code.nlocals(),
            code.argcount(),
            code.posonlyargcount(),
            code.kwonlyargcount(),
            code.flags(),
            varnames,
            names,
            code.cellvars().to_vec(),
            code.freevars().to_vec(),
            code.code().to_vec(),
            code.exceptiontable().to_vec(),
            consts,
            code.positions().to_vec(),
        core::cell::RefCell::new(None)))
        .into_raw()
        .cast::<Header>()
    }
}

