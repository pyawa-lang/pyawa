// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Frame {
    /// 热路径读局部槽（无 `RefCell` 借用旗；GIL 下单线程执行保证不别名）。
    #[inline]
    pub(crate) fn  locals_ref(&self) -> &Vec<Option<NonNull<Header>>> {
        // SAFETY: 执行器持有帧时不与其它 `&mut` 局部别名重叠。
        unsafe { &*self.locals.get() }
    }

    /// 热路径写局部槽。
    #[inline]
    pub(crate) fn  locals_mut(&self) -> &mut Vec<Option<NonNull<Header>>> {
        // SAFETY: 同上。
        unsafe { &mut *self.locals.get() }
    }

    /// 热路径读值栈。
    #[inline]
    pub(crate) fn  stack_ref(&self) -> &Vec<TaggedValue> {
        // SAFETY: 同上。
        unsafe { &*self.stack.get() }
    }

    /// 热路径写值栈。
    #[inline]
    pub(crate) fn  stack_mut(&self) -> &mut Vec<TaggedValue> {
        // SAFETY: 同上。
        unsafe { &mut *self.stack.get() }
    }

    /// **临时插桩**（第 171／172 轮）：看一眼值栈（底在前 ✓）；**借用**身份指针（不 incref）。
    pub fn stack_snapshot(&self, instance: &Instance) -> Vec<NonNull<Header>> {
        self.stack_ref()
            .iter()
            .copied()
            .filter_map(|slot| slot.identity_ptr(instance))
            .collect()
    }
    /// **`frame.clear()` 的实现**（round 126）：释放局部槽（含形参 ✓）、值栈、cell、恢复点、
    /// 回溯挂起与 `f_back`；**保留** `code`／`globals`／`namespace`／`f_builtins` ✓。
    pub fn clear_for_python(&self, instance: &Instance) {
        for (index, slot) in self.locals_mut().iter_mut().enumerate() {
            if let Some(value) = slot.take() {
                if crate::diag::dangling_mode() {
                    instance.assert_live(value, &format!("clear 局部槽 {index}"));
                }
                // SAFETY: 该引用由本帧持有。
                unsafe { instance.release_object(value.as_ptr()) };
            }
        }
        for value in core::mem::take(&mut *self.stack_mut()) {
            value.drop_owned(instance);
        }
        for cell in self.cells.borrow_mut().iter_mut() {
            if let Some(value) = cell.take() {
                // SAFETY: 同上。
                unsafe { instance.release_object(value.as_ptr()) };
            }
        }
        if let Some(point) = self.resume.borrow_mut().take() {
            for value in point.stack {
                value.drop_owned(instance);
            }
        }
        if let Some(exception) = self.pending_raise.borrow_mut().take() {
            // SAFETY: 同上。
            unsafe { instance.release_object(exception.as_ptr()) };
        }
        if let Some(parent) = self.f_back.borrow_mut().take() {
            // SAFETY: 同上。
            unsafe { instance.release_object(parent.as_ptr()) };
        }
        // **A-2b**：委托链状态只在挂起态有意义；清帧时归零（无引用可还，纯卫生）。
        self.suspended_yield_from.set(false);
        self.yield_from_return_target.set(0);
        // **A-4 P0**：续点的 `memo` 是本帧持有的引用 ⇒ 清帧必须归还；延迟目标只是借用。
        self.finish_suspension(instance);
        self.deferred_target.set(None);
        self.native_plan_armed.set(false);
        // **A-4 P2/P3**：未消费的完成模式（`Override`／`NextDefault`）也是本帧持有的引用。
        if let Some(mode) = self.call_completion.borrow_mut().take() {
            match mode {
                CallCompletion::Override(value) | CallCompletion::NextDefault(value) => {
                    // SAFETY: 这份由本帧持有。
                    unsafe { instance.release_object(value.as_ptr()) };
                }
                CallCompletion::Result | CallCompletion::Text(_) | CallCompletion::NativeChild => {}
            }
        }
    }

    /// **把值栈截到 `depth`**（第 164 轮）——异常处理块入口必须弹到 `co_exceptiontable` 记的深度 ✓
    /// （`BC-54`／`decode.rs` 的注释就写着「`depth` 是进入处理块时要弹到的栈深」✓，而派发器**漏了这一步** ✗）。
    /// 返回被弹下来的值 ✓（**调用方负责归还引用** ✓）；标签槽在此物化。
    pub fn truncate_stack(&self, instance: &Instance, depth: usize) -> Vec<NonNull<Header>> {
        let stack = self.stack_mut();
        let mut removed = Vec::new();
        while stack.len() > depth {
            match stack.pop() {
                Some(value) => removed.push(value.into_owned_ptr(instance)),
                None => break,
            }
        }
        removed
    }
    /// 注册这个类型时的槽位表：`dealloc` ＋ `traverse`／`clear`（`OM-12`：帧可成环）。
    /// **让出 `f_locals`** ✓（`sys._getframe().f_locals` ✓）：照参照给一份**快照 `dict`** ✓
    ///（实测 3.14：`type(frame.f_locals).__name__` ⇒ **`dict`** ✓）。
    ///
    /// **如实说** ✗：只收 `co_varnames` 里**已绑定**的那些 ✓（`cellvars`／`freevars` 随后补 ✓）。
    pub fn locals_snapshot(&self, instance: &Instance) -> NonNull<Header> {
        // **模块／类帧** ✓：`f_locals` **就是那个命名空间** ✓（实测参照在模块级给 10 项 ⇒ 不是空表 ✓）。
        if let Some(namespace) = self.namespace() {
            // SAFETY: 命名空间由帧持有 ✓，这里新增一份引用交给调用方 ✓。
            unsafe { instance.incref_object(namespace.as_ptr()) };
            return namespace;
        }
        let dict = instance.new_dict();
        let Some(code_header) = self.code() else {
            return dict;
        };
        // SAFETY: code 由帧持有，存活。
        let code = unsafe { &*code_header.as_ptr().cast::<crate::CodeObject>() };
        // **localsplus 全表**（round 83）：除了 `co_varnames` 还要收 **cell/free 槽** ✓
        // —— 参照的 `f_locals` 快照含闭包槽（`test_frame.test_closure_with_inline_comprehension`
        // 的 `KeyError: 'k'` 就是漏了 cellvar ✓）。
        for slot in 0..self.kinds().len() {
            if let Ok(Some(value)) = self.local(slot) {
                let name = crate::executor::format::localsplus_name(code, slot);
                instance.dict_set(dict, &name, value);
            }
        }
        dict
    }

    pub fn slots() -> Slots {
        Slots::new(Self::dealloc)
            .with_traverse(frame_traverse)
            .with_clear(frame_clear)
            // **帧的 `repr`**（task-43）：参照实测
            // `<frame at 0x…, file '<文件名>', line <行>, code <代码名>>` ✓
            // （`test_unicodedata`／traceback 一族会打它；先前退化成 `<frame object at 0x…>` ✗）。
            .with_repr(frame_repr)
            // **属性面** ✓（第 230 轮）：`f_locals` ✓（`_collections_abc.py:89` 要它 ✓）。
            .with_getattr(frame_getattr)
    }

    /// 按 code object 的尺寸建帧，并**复制一份对 code 的引用**由帧持有（`BC-42`）。
    pub fn for_code(ty: NonNull<TypeObject>, code: &Owned<'_, CodeObject>) -> Self {
        let info = code.get();
        let locals = info.take_frame_locals(info.nlocals());
        Self::for_code_with_locals(ty, code, locals)
    }

    /// **W6-4**：用调用方已绑好的 locals 建帧（不再从池里另取一块再 swap）。
    pub(crate) fn for_code_with_locals(
        ty: NonNull<TypeObject>,
        code: &Owned<'_, CodeObject>,
        locals: Vec<Option<NonNull<Header>>>,
    ) -> Self {
        let info = code.get();
        let code_reference = code.clone().into_raw().cast::<Header>();
        Self {
            header: Header::new(ty),
            code: RefCell::new(Some(code_reference)),
            f_back: RefCell::new(None),
            locals: UnsafeCell::new(locals),
            shape_cache: RefCell::new(Vec::new()),
            namespace: RefCell::new(None),
            globals: RefCell::new(None),
            stack: UnsafeCell::new(info.take_frame_stack(info.stacksize())),
            cells: RefCell::new(info.take_frame_cells(info.ncellvars() + info.nfreevars())),
            layout: info.layout_ptr(),
            instruction_pointer: Cell::new(0),
            exception_cursor: Cell::new(0),
            pending_raise: RefCell::new(None),
            trace_active: Cell::new(false),
            trace_last_line: Cell::new(-1),
            resume: RefCell::new(None),
            stacksize: info.stacksize(),
            suspended: Cell::new(false),
            generator: RefCell::new(None),
            suspended_yield_from: Cell::new(false),
            yield_from_return_target: Cell::new(0),
            suspension: RefCell::new(None),
            deferred_target: Cell::new(None),
            call_completion: RefCell::new(None),
            native_plan_armed: Cell::new(false),
        }
    }

    /// 池中已 `frame_clear` 的帧：原地装入 code／locals（保留 header／GC 链，免整帧
    /// `drop_in_place`＋临时 `Frame` 构造）。`code_header` 须为**新引用**（本帧接手）。
    ///
    /// # Safety
    /// `ptr` 必须指向本实例帧池里、已 clear、仍挂 live／GC 链的 `Frame`。
    pub(crate) unsafe fn reinit_cleared(
        ptr: NonNull<Self>,
        code_header: NonNull<Header>,
        locals: Vec<Option<NonNull<Header>>>,
    ) {
        // SAFETY: 调用方保证 ptr 为已 clear 的存活帧。
        let frame = unsafe { &mut *ptr.as_ptr() };
        // SAFETY: code_header 为新引用，且为 CodeObject。
        let info = unsafe { &*code_header.as_ptr().cast::<crate::code::CodeObject>() };
        *frame.code.borrow_mut() = Some(code_header);
        *frame.f_back.borrow_mut() = None;
        *frame.locals_mut() = locals;
        frame.shape_cache.borrow_mut().clear();
        *frame.namespace.borrow_mut() = None;
        *frame.globals.borrow_mut() = None;
        *frame.stack_mut() = info.take_frame_stack(info.stacksize());
        *frame.cells
            .borrow_mut() = info.take_frame_cells(info.ncellvars() + info.nfreevars());
        frame.layout = info.layout_ptr();
        frame.instruction_pointer.set(0);
        frame.exception_cursor.set(0);
        *frame.pending_raise.borrow_mut() = None;
        frame.trace_active.set(false);
        frame.trace_last_line.set(-1);
        *frame.resume.borrow_mut() = None;
        frame.stacksize = info.stacksize();
        frame.suspended.set(false);
        *frame.generator.borrow_mut() = None;
        frame.suspended_yield_from.set(false);
        frame.yield_from_return_target.set(0);
        *frame.suspension.borrow_mut() = None;
        frame.deferred_target.set(None);
        *frame.call_completion.borrow_mut() = None;
        frame.native_plan_armed.set(false);
    }

    /// **`__build_class__`**：造一个把局部变量放在**映射**里的帧（类体／模块级代码用）。
    ///
    /// `namespace` 是**新引用**，由帧接手（`traverse`／`clear` 会释放它）。
    pub fn for_code_with_namespace(
        ty: NonNull<TypeObject>,
        code: &Owned<'_, CodeObject>,
        namespace: NonNull<Header>,
    ) -> Self {
        let frame = Self::for_code(ty, code);
        *frame.namespace.borrow_mut() = Some(namespace);
        frame
    }

    /// 本帧的命名空间映射（**借用**；不是映射帧则为 `None`）。
    pub fn namespace(&self) -> Option<NonNull<Header>> {
        *self.namespace.borrow()
    }

    /// **`f_generator`**（round 83）：设置本帧所属的生成器／协程（**借用**，不持有引用）。
    ///
    /// **round 315**：改成借用以**断开 generator↔frame 强引用环**；生成器对象持有帧，
    /// `generator_clear` 在释放帧前把这里清 None（外部若还持有帧也不会留下悬垂）。
    pub fn set_generator_borrowed(&self, generator: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        core::mem::replace(&mut *self.generator.borrow_mut(), generator)
    }

    /// 本帧所属的生成器／协程（**借用**）。
    pub fn generator(&self) -> Option<NonNull<Header>> {
        *self.generator.borrow()
    }

    /// **`BC-57`**：本帧的全局映射（**借用**；没有就是 `None`）。
    ///
    /// 模块体没有单独的一层 ⇒ 调用方按"命名空间即全局"处理（`effective_globals`）。
    pub fn globals(&self) -> Option<NonNull<Header>> {
        *self.globals.borrow()
    }

    /// 设置全局映射（**新引用**，由帧接手）。
    pub fn set_globals(&self, mapping: NonNull<Header>) {
        *self.globals.borrow_mut() = Some(mapping);
    }

    /// 本帧的**有效全局映射**：显式的全局表，没有就是命名空间（模块体）。
    pub fn effective_globals(&self) -> Option<NonNull<Header>> {
        self.globals().or_else(|| self.namespace())
    }

    /// 帧持有的 code object 裸引用（**借用**）。
    pub fn code(&self) -> Option<NonNull<Header>> {
        *self.code.borrow()
    }

    /// **`f_back`**（task-43）：调用者帧（**借用**；入口帧给 `None` ✓）。
    pub fn f_back(&self) -> Option<NonNull<Header>> {
        *self.f_back.borrow()
    }

    /// 设置 `f_back`（**接手一份新引用** ✓），返回被顶下来的那份（调用方负责释放 ✓）。
    pub fn set_f_back(&self, frame: Option<NonNull<Header>>) -> Option<NonNull<Header>> {
        self.f_back.replace(frame)
    }

    /// **取走 `f_back`**（round 119）：生成器挂起时断链用 ✓ —— 返回的引用由调用方释放 ✓。
    pub fn take_f_back(&self) -> Option<NonNull<Header>> {
        self.f_back.borrow_mut().take()
    }

    /// **BC-43**：值栈上界。
    pub fn stacksize(&self) -> usize {
        self.stacksize
    }

    /// 值栈当前深度。
    pub fn depth(&self) -> usize {
        self.stack_ref().len()
    }

    /// **W3a**：按指令字节偏移取"安全形状"缓存（`kind == 0` 表示这个偏移还没缓存过）。
    pub(crate) fn shape_cache_entry(&self, offset: usize) -> ShapeCacheEntry {
        self.shape_cache.borrow().get(offset / 2).copied().unwrap_or_default()
    }

    /// 写入"安全形状"缓存（偏移按 2 字节指令对齐，所以索引是 `offset / 2`）。
    pub(crate) fn set_shape_cache_entry(&self, offset: usize, entry: ShapeCacheEntry) {
        let mut cache = self.shape_cache.borrow_mut();
        let index = offset / 2;
        if cache.len() <= index {
            cache.resize(index + 1, ShapeCacheEntry::default());
        }
        cache[index] = entry;
    }

    /// **BC-43**：入栈。`value` 是**新引用**（`OM-16`），成功后由帧托管；
    /// 失败（栈满）时**引用仍归调用方**。
    pub fn push(&self, value: NonNull<Header>) -> Result<(), FrameError> {
        self.push_tagged(TaggedValue::from_ptr(value))
    }

    /// 压入标签槽或指针槽（B Phase1）。
    #[inline]
    pub fn push_tagged(&self, value: TaggedValue) -> Result<(), FrameError> {
        let stack = self.stack_mut();
        if stack.len() >= self.stacksize {
            return Err(FrameError::StackOverflow { capacity: self.stacksize });
        }
        stack.push(value);
        Ok(())
    }

    /// 交换栈顶与"从栈顶往下第 `index` 项"（**1 起数**；参照实现的 `SWAP(i)`）。
    ///
    /// `index < 2` 是空操作（自己换自己）；越界报 `StackUnderflow`。
    /// **`PYAWA_STACK_DEBUG` 的缓存开关**（round 204 性能修 ✗）：这些诊断点在 `pop`／`peek`／
    /// `swap` 里——**每条字节码**都会走，原先每次 `std::env::var_os`（未缓存 ✗）⇒ 每个栈操作都
    /// 两次系统调用级查找，实测 `test_userstring` 里占比可观。缓存后零成本 ✓。
    pub(crate) fn  stack_debug() -> bool {
        static FLAG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        crate::diag::flag_cached("PYAWA_STACK_DEBUG", &FLAG)
    }

    pub fn swap_from_top(&self, index: usize) -> Result<(), FrameError> {
        let stack = self.stack_mut();
        let length = stack.len();
        if index == 0 || index > length {
            if Self::stack_debug() {
                eprintln!("[stack_underflow] swap_from_top index={index} len={length}；回溯：\n{}", std::backtrace::Backtrace::force_capture());
            }
            return Err(FrameError::StackUnderflow);
        }
        stack.swap(length - 1, length - index);
        Ok(())
    }

    /// **BC-43**／**BC-46**：出栈并**交出**一份对象引用（标签槽在此物化）。
    pub fn pop(&self, instance: &Instance) -> Result<NonNull<Header>, FrameError> {
        Ok(self.pop_tagged()?.into_owned_ptr(instance))
    }

    /// 出栈为标签字（调用方按槽类型 `drop_owned`／`into_owned_ptr`）。
    #[inline]
    pub fn pop_tagged(&self) -> Result<TaggedValue, FrameError> {
        let stack = self.stack_mut();
        let depth = stack.len();
        let popped = stack.pop();
        // 诊断开关只在**失败**时查（正常路径不再每弹一次读 `OnceLock`）。
        if popped.is_none() && Self::stack_debug() {
            eprintln!("[pop] 弹前深={depth}");
            eprintln!("[stack_underflow] pop() 空栈；回溯：\n{}", std::backtrace::Backtrace::force_capture());
        }
        popped.ok_or(FrameError::StackUnderflow)
    }

    /// **W3c**：热路径出栈并物化。
    #[inline]
    pub(crate) fn pop_fast(&self, instance: &Instance) -> NonNull<Header> {
        self.pop_tagged_fast().into_owned_ptr(instance)
    }

    /// **W3c**：热路径出栈为标签字。
    #[inline]
    pub(crate) fn pop_tagged_fast(&self) -> TaggedValue {
        self.stack_mut().pop().expect("有效字节码的值栈不会下溢")
    }

    /// **W3c**：热路径顶读身份指针（不转移所有权、标签不 incref）。
    #[inline]
    pub(crate) fn peek_fast(&self, instance: &Instance) -> NonNull<Header> {
        self.peek_tagged_fast()
            .identity_ptr(instance)
            .expect("值栈顶可映射为对象身份")
    }

    /// **W3c**：热路径顶读标签字（不转移所有权、不物化）。
    #[inline]
    pub(crate) fn peek_tagged_fast(&self) -> TaggedValue {
        *self.stack_ref().last().expect("有效字节码的值栈不会空读")
    }

    /// 只看栈顶身份指针（**借用**，不转移所有权）。
    pub fn peek(&self, instance: &Instance) -> Result<NonNull<Header>, FrameError> {
        self.peek_tagged()?
            .identity_ptr(instance)
            .ok_or(FrameError::StackUnderflow)
    }

    /// 只看栈顶标签字（不转移所有权）。
    pub fn peek_tagged(&self) -> Result<TaggedValue, FrameError> {
        let top = self.stack_ref().last().copied();
        if top.is_none() && Self::stack_debug() {
            eprintln!("[stack_underflow] peek() 空栈；回溯：\n{}", std::backtrace::Backtrace::force_capture());
        }
        top.ok_or(FrameError::StackUnderflow)
    }

    /// 从栈顶往下第 `index` 项（**1 起数**）；身份指针借用。
    pub fn peek_from_top(&self, instance: &Instance, index: usize) -> Result<NonNull<Header>, FrameError> {
        self.peek_tagged_from_top(index)?
            .identity_ptr(instance)
            .ok_or(FrameError::StackUnderflow)
    }

    /// 从栈顶往下第 `index` 项的标签字（**1 起数**，不转移所有权）。
    pub fn peek_tagged_from_top(&self, index: usize) -> Result<TaggedValue, FrameError> {
        let stack = self.stack_ref();
        if index == 0 || index > stack.len() {
            if Self::stack_debug() {
                eprintln!("[stack_underflow] peek_from_top index={index} len={}；回溯：\n{}", stack.len(), std::backtrace::Backtrace::force_capture());
            }
            return Err(FrameError::StackUnderflow);
        }
        Ok(stack[stack.len() - index])
    }

    /// **BC-44**：局部槽数。
    pub fn local_count(&self) -> usize {
        self.locals_ref().len()
    }

    /// **W3c**：无 cell/free 槽时直读 locals（热路径）。
    #[inline]
    pub(crate) fn has_cells(&self) -> bool {
        !self.slot_map().is_empty()
    }

    #[inline]
    pub(crate) fn local_plain(&self, slot: usize) -> Option<NonNull<Header>> {
        self.locals_ref().get(slot).copied().flatten()
    }

    /// 读**槽**（**借用**）。cell／free 槽给的是**那个 cell 对象**（闭包元组要的正是它，
    /// 实测 `LOAD_FAST_BORROW <cell 槽>; BUILD_TUPLE 1`）。
    pub fn local(&self, slot: usize) -> Result<Option<NonNull<Header>>, FrameError> {
        // 读：cell／free 槽**一律**走 `cells` ✓（`MAKE_CELL` 之后槽里放的就是**cell** ✓ ——
        // 第 266 轮实测：改成"只在追加槽上转"会**回归** `closure_runtime` ✗ ⇒ 读的语义不动 ✓）。
        if let Some(cell) = self.cell_index(slot) {
            return self.cell_at(cell);
        }
        let locals = self.locals_ref();
        locals
            .get(slot)
            .copied()
            .ok_or_else(|| {
                eprintln!("[插桩-local] 槽 {slot} 越界：locals={} kinds={:?} map={:?} ip={}",
                    locals.len(), self.kinds(), self.slot_map(), self.instruction_pointer.get());
                FrameError::SlotOutOfRange { slot, count: locals.len(), site: "local" }
            })
    }

    /// 槽号 → `cells` 下标（非 cell／free 槽给 `None`）。
    pub(crate) fn  cell_index(&self, slot: usize) -> Option<usize> {
        self.slot_map().get(slot).copied().flatten()
    }

    pub(crate) fn  cell_at(&self, index: usize) -> Result<Option<NonNull<Header>>, FrameError> {
        let cells = self.cells.borrow();
        match cells.get(index).copied() {
            Some(value) => Ok(value),
            None => {
                eprintln!(
                    "[插桩-cell_at] cell 序号 {index} 越界：cells={} kinds={:?} map={:?} ip={}",
                    cells.len(), self.kinds(), self.slot_map(), self.instruction_pointer.get()
                );
                Err(FrameError::SlotOutOfRange { slot: index, count: cells.len(), site: "cell_at" })
            }
        }
    }

    /// **W4b-4**：原地改同址局部（旧值就是同一个指针，不返回/不释放）。
    pub(crate) fn replace_local_same(
        &self,
        slot: usize,
        value: NonNull<Header>,
    ) -> Result<(), FrameError> {
        if self.slot_kind(slot) != SlotKind::Local {
            return Err(FrameError::SlotOutOfRange {
                slot,
                count: self.locals_ref().len(),
                site: "replace_local_same",
            });
        }
        let locals = self.locals_mut();
        match locals.get_mut(slot) {
            Some(cell) => {
                *cell = Some(value);
                Ok(())
            }
            None => Err(FrameError::SlotOutOfRange {
                slot,
                count: locals.len(),
                site: "replace_local_same",
            }),
        }
    }

    /// **`MAKE_CELL` 的初值来源**：读**原样的**局部槽（此时它还可能是参数值，不是 cell）。
    pub fn raw_local(&self, slot: usize) -> Option<NonNull<Header>> {
        self.locals_ref().get(slot).copied().flatten()
    }

    /// 这个槽是不是 cell／free（`MAKE_CELL` 与调试用）。
    pub(crate) fn  kinds(&self) -> &[SlotKind] {
        // SAFETY: 帧持有 code 的引用，布局在 code 存活期间不变。
        unsafe { &self.layout.as_ref().kinds }
    }

    pub(crate) fn  slot_map(&self) -> &[Option<usize>] {
        // SAFETY: 同上。
        unsafe { &self.layout.as_ref().slot_to_cell }
    }

    pub fn slot_kind(&self, slot: usize) -> SlotKind {
        self.kinds().get(slot).copied().unwrap_or(SlotKind::Local)
    }

    /// 写局部槽：`value` 是**新引用**；返回被顶下来的旧引用，**调用方负责释放**。
    pub fn set_local(
        &self,
        slot: usize,
        value: Option<NonNull<Header>>,
    ) -> Result<Option<NonNull<Header>>, FrameError> {
        // **只有自由槽的写才落到 `cells`**：cell 槽在 `MAKE_CELL` **之前**放的是**值**
        // （形参绑定走这里）——第 84 轮的真凶二：把形参值写进 `cells` 会让 `MAKE_CELL`
        // 取不到初值（`raw_local` 已是 None）⇒ 读出来是空 cell ✗。
        // **转到 `cells` 的条件** ✓（第 266 轮真 bug 修 ✗）：`cells` 里放的是**追加的** cell／free ✓
        // （它们的槽号 ≥ `locals` 的长度 ✓）；而**形参 cell** 的槽号 < `nlocals` ✓ ⇒ 它在 `MAKE_CELL`
        // **之前**放的是**值** ✓（形参绑定就走 `locals` ✓）⇒ 不能提前搬走 ✗（第 84 轮的真凶二 ✓）。
        // 先前只认 `SlotKind::Free` ✗ ⇒ **`Cell` 槽**（尤其追加的那些 ✓）直接落进 `locals` ✗ ⇒ 越界 ✗
        // —— 实测 `import os` 的 `SlotOutOfRange { slot: 5, count: 5, site: "set_local" }` 正是它 ✓。
        if self.slot_kind(slot) != SlotKind::Local
            && slot >= self.locals_ref().len()
            && self.cell_index(slot).is_some()
        {
            let cell = self.cell_index(slot).expect("刚查过 ✓");
            return self.set_cell_at(cell, value);
        }
        let locals = self.locals_mut();
        let count = locals.len();
        match locals.get_mut(slot) {
            Some(slot) => Ok(core::mem::replace(slot, value)),
            None => {
                eprintln!("[插桩-set_local] 槽 {slot} 越界：locals={count} kinds={:?} map={:?}",
                    self.kinds(), self.slot_map());
                Err(FrameError::SlotOutOfRange { slot, count, site: "set_local" })
            }
        }
    }

    pub(crate) fn  set_cell_at(
        &self,
        index: usize,
        value: Option<NonNull<Header>>,
    ) -> Result<Option<NonNull<Header>>, FrameError> {
        let mut cells = self.cells.borrow_mut();
        let count = cells.len();
        match cells.get_mut(index) {
            Some(slot) => Ok(core::mem::replace(slot, value)),
            None => {
                eprintln!("[插桩-set_cell_at] cell 序号 {index} 越界：cells={count} kinds={:?} map={:?}",
                    self.kinds(), self.slot_map());
                Err(FrameError::SlotOutOfRange { slot: index, count, site: "set_cell_at" })
            }
        }
    }

    /// **建帧时装入闭包**（`CPython` 3.11+ 在建帧阶段做，`COPY_FREE_VARS` 只是兼容指令）：
    /// 第 i 个自由槽 ← 闭包元组第 i 项（**cell 对象**）。调用方负责为每一项新增引用。
    pub fn install_closure(&self, closure: &[NonNull<Header>]) -> usize {
        let mut installed = 0;
        for (index, kind) in self.kinds().iter().enumerate() {
            if *kind != SlotKind::Free {
                continue;
            }
            if let Some(item) = closure.get(installed) {
                if let Some(cell) = self.cell_index(index) {
                    let _ = self.set_cell_at(cell, Some(*item));
                }
            }
            installed += 1;
        }
        installed
    }

    /// **BC-45**：cell／free 槽数。
    pub fn cell_count(&self) -> usize {
        self.cells.borrow().len()
    }

    /// 读 cell 槽（**借用**）；`slot` 是**槽号**（localsplus），不是 cell 序号。
    pub fn cell(&self, slot: usize) -> Result<Option<NonNull<Header>>, FrameError> {
        match self.cell_index(slot) {
            Some(index) => self.cell_at(index),
            None => {

                Err(FrameError::SlotOutOfRange { slot, count: self.cells.borrow().len(), site: "cell/set_cell" })
            }
        }
    }

    /// 写 cell 槽：`value` 是**新引用**；返回旧引用，**调用方负责释放**。
    pub fn set_cell(
        &self,
        slot: usize,
        value: Option<NonNull<Header>>,
    ) -> Result<Option<NonNull<Header>>, FrameError> {
        // **`slot` 是槽号（localsplus），不是 cell 序号** —— 第 84 轮定位到的真凶：
        // 这里原先直接 `cells.get_mut(slot)`，于是 `MAKE_CELL 1`（外层唯一那个 cell 在槽 1、
        // 而 `cells` 只有 1 格）就报 `SlotOutOfRange { slot: 1, count: 1 }`。
        match self.cell_index(slot) {
            Some(index) => self.set_cell_at(index, value),
            None => {

                Err(FrameError::SlotOutOfRange { slot, count: self.cells.borrow().len(), site: "cell/set_cell" })
            }
        }
    }

    /// **BC-42**：指令指针（**码元**单位）。
    pub fn instruction_pointer(&self) -> usize {
        self.instruction_pointer.get()
    }

    /// 设置指令指针（跳转／推进）。
    pub fn set_instruction_pointer(&self, offset: usize) {
        self.instruction_pointer.set(offset);
    }

    /// **BC-42**：异常表游标（字节偏移）。
    pub fn exception_cursor(&self) -> usize {
        self.exception_cursor.get()
    }

    /// 设置异常表游标。
    pub fn set_exception_cursor(&self, offset: usize) {
        self.exception_cursor.set(offset);
    }

    /// 是否挂起（`BC-47`）。
    pub fn is_suspended(&self) -> bool {
        self.suspended.get()
    }

    /// **A-2b**：是否存在"挂起于 `yield from`"的标记（`_PyGen_yf` 等价的前置判据）。
    pub fn suspended_yield_from(&self) -> bool {
        self.suspended_yield_from.get()
    }

    /// **A-2b**：设置"挂起于 `yield from`"标记（`YIELD_VALUE` 挂起时按 oparg＋接收者判定）。
    pub fn set_suspended_yield_from(&self, suspended: bool) {
        self.suspended_yield_from.set(suspended);
    }

    /// **A-2b**：`SEND` 前向目标（`END_SEND` 码元）；链路由在"内层返回"时用它。
    pub fn yield_from_return_target(&self) -> usize {
        self.yield_from_return_target.get()
    }

    /// **A-2b**：记录本次 `yield from` 的 `SEND` 前向目标（`SEND` 执行时写）。
    pub fn set_yield_from_return_target(&self, target: usize) {
        self.yield_from_return_target.set(target);
    }

    // ------------------------------------------------------------------ //
    // **A-4 P0**：挂起内核（每帧续点）
    // ------------------------------------------------------------------ //

    /// 续点是否属于**同一条指令**（重放判定）。
    pub(crate) fn suspension_matches(&self, opcode: u8, instruction_pointer: usize) -> bool {
        self.suspension.borrow().as_ref().is_some_and(|state| {
            state.opcode == opcode && state.instruction_pointer == instruction_pointer
        })
    }

    /// 登记续点（同一条指令重放时保留已有 `memo`／`cursor`）。
    pub(crate) fn begin_suspension(&self, opcode: u8, instruction_pointer: usize, operand_slots: u8) {
        let mut slot = self.suspension.borrow_mut();
        if slot.as_ref().is_some_and(|state| {
            state.opcode == opcode && state.instruction_pointer == instruction_pointer
        }) {
            return;
        }
        *slot = Some(Box::new(Suspension {
            opcode,
            instruction_pointer,
            operand_slots,
            armed: false,
            memo: Vec::new(),
            cursor: 0,
            capture_stop_iteration: false,
            pending_exception: None,
            native_plan: None,
            chain_plan: None,
        }));
    }

    /// 允许／禁止把脚本调用交回驱动（只在可能回调用户代码的区间置位）。
    pub(crate) fn arm_suspension(&self, armed: bool) {
        if let Some(state) = self.suspension.borrow_mut().as_mut() {
            state.armed = armed;
        }
    }

    pub(crate) fn has_suspension(&self) -> bool {
        self.suspension.borrow().is_some()
    }

    pub(crate) fn suspension_armed(&self) -> bool {
        self.suspension
            .borrow()
            .as_ref()
            .is_some_and(|state| state.armed)
    }

    /// 重放时消费一个已完成的子调用结果（**返回新引用**；`memo` 自己那份仍留到 finish）。
    pub(crate) fn suspension_memo_hit(&self, instance: &Instance) -> Option<NonNull<Header>> {
        let mut slot = self.suspension.borrow_mut();
        let state = slot.as_mut()?;
        let value = *state.memo.get(state.cursor)?;
        state.cursor += 1;
        // SAFETY: `memo` 里那一份由续点持有，这里新增一份交给调用方。
        unsafe { instance.incref_object(value.as_ptr()) };
        Some(value)
    }

    /// **A-4 P3**：置/清"把子调用的 `StopIteration` 当耗尽捕获"标志。
    pub(crate) fn set_capture_stop_iteration(&self, capture: bool) {
        if let Some(state) = self.suspension.borrow_mut().as_mut() {
            state.capture_stop_iteration = capture;
        }
    }

    pub(crate) fn captures_stop_iteration(&self) -> bool {
        self.suspension
            .borrow()
            .as_ref()
            .is_some_and(|state| state.capture_stop_iteration)
    }

    /// 驱动捕获子帧的 `StopIteration`（**接手**一份引用），等重放时由 handler 取走。
    pub(crate) fn store_suspension_exception(&self, instance: &Instance, exception: NonNull<Header>) {
        if let Some(state) = self.suspension.borrow_mut().as_mut() {
            if let Some(previous) = state.pending_exception.replace(exception) {
                // SAFETY: 旧的那份由本状态交出。
                unsafe { instance.release_object(previous.as_ptr()) };
            }
        } else {
            // SAFETY: 没有续点 ⇒ 归还调用方交来的那份。
            unsafe { instance.release_object(exception.as_ptr()) };
        }
    }

    /// 重放时取走被捕获的异常（所有权交给调用方）。
    pub(crate) fn take_suspension_exception(&self) -> Option<NonNull<Header>> {
        self.suspension
            .borrow_mut()
            .as_mut()
            .and_then(|state| state.pending_exception.take())
    }

}

