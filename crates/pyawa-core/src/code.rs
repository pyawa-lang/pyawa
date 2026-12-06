//! code object —— 帧与执行器需要的元信息（`docs/SPEC-bytecode.md` §2.4、§9）。
//!
//! **当前是最小面**：带"尺寸、字节串与常量表"。`BC-4` 要求的完整 `co_*` 表面（`co_names`／
//! `co_positions()`／`_varname_from_oparg()`… 见 `SPEC-bytecode.md` §2.4）随编译管线一起补——
//! 那需要值表示与容器，现在写会替 `SPEC-object-model.md` §12 做主。

use crate::HotId;
use core::cell::RefCell;
use core::ptr::NonNull;

use crate::header::Header;
use crate::instance::Instance;
use crate::py_object;
use crate::type_object::Slots;

/// **`localsplus` 的格子种类** ✓（第 261 轮抽出：**一处真相** ✓ —— 编入器的不变量检查与
/// 运行期帧都读它 ✓）。规矩：`varnames` 在前 ✓；`cellvars` 里**已经是形参**的**复用**那个槽 ✓、
/// 其余**追加** ✓；`freevars` 再追加 ✓。
pub fn localsplus_kinds_from(
    nlocals: usize,
    varnames: &[String],
    cellvars: &[String],
    nfreevars: usize,
) -> Vec<SlotKind> {
    let mut kinds = vec![SlotKind::Local; nlocals];
    for cell in cellvars {
        match varnames.iter().position(|name| name == cell) {
            Some(index) => kinds[index] = SlotKind::Cell,
            None => kinds.push(SlotKind::Cell),
        }
    }
    for _ in 0..nfreevars {
        kinds.push(SlotKind::Free);
    }
    kinds
}

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub(crate) enum QuickFused {
    AddConstLocal { local: u32, amount: i64, next_offset: usize },
    AddConstLocalFromStoreLoad { store_slot: u32, local: u32, amount: i64, next_offset: usize },
    AddLenList { store_slot: u32, local: u32, global_index: u32, next_offset: usize },
    AddAttrLocal { store_slot: u32, local: u32, global_index: u32, attr_index: u32, attr_offset: usize, next_offset: usize },
    StoreAttrConst { store_slot: u32, amount: i64, global_index: u32, attr_index: u32, attr_offset: usize, next_offset: usize },
    /// **W8-3**：`LOAD_FAST_BORROW obj; LOAD_ATTR 名` 直接读本地对象属性。
    LoadAttrLocal { local: u32, attr_index: u32, attr_offset: usize, next_offset: usize },
    /// **W9-P1**：本地 int 二元运算（可带 STORE_FAST）；直接读本地槽，不压栈/不增删引用。
    LocalBinary { a: u32, b: u32, op: u8, store: Option<u32>, next_offset: usize },
    /// **W9-P2**：`BINARY_OP add/sub; STORE_FAST c` 合并为一次分派（精确 int）。
    BinaryStore { op: u8, store: u32, next_offset: usize },
    /// **W9-P3**：`LOAD_FAST i; LOAD_CONST/SMALL n; COMPARE_OP; POP_JUMP_IF_*` 本地 int 条件跳转。
    CompareConstJump { local: u32, value: i64, op: u8, jump_if_true: bool, target: usize, next_offset: usize },
    /// **W8-4**：`LOAD_FAST_BORROW obj; LOAD_SMALL_INT c; STORE_ATTR 名` 直接写。
    StoreAttrLocalConst { local: u32, amount: i64, attr_index: u32, attr_offset: usize, next_offset: usize },
}

#[derive(Clone, Copy)]
pub(crate) struct AttrInline {
    pub(crate) kind: u8,
    pub(crate) type_address: usize,
    pub(crate) type_version: u64,
    pub(crate) mapping_address: usize,
    pub(crate) keys_version: u64,
    pub(crate) position: usize,
    pub(crate) key_address: usize,
    pub(crate) value_address: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct GlobalInline {
    pub(crate) globals_address: usize,
    pub(crate) globals_version: u64,
    pub(crate) mapping_address: usize,
    pub(crate) keys_version: u64,
    pub(crate) position: usize,
    pub(crate) key_address: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockIterator {
    Range,
    ListTuple,
}

#[derive(Clone, Copy)]
pub(crate) enum BlockBody {
    AddConst { local: u32, amount: i64 },
    AddLen { local: u32, global_index: u32 },
    AddAttr { local: u32, global_index: u32, attr_index: u32, attr_offset: usize },
    StoreAttr { global_index: u32, attr_index: u32, attr_offset: usize },
    /// **W6-7**：`total += loop_var`（list/tuple 迭代；单轮块融合）。
    AddLocal { local: u32 },
}

#[derive(Clone, Copy)]
pub(crate) struct QuickBlock {
    pub(crate) store_slot: u32,
    pub(crate) body: BlockBody,
    pub(crate) iterator: BlockIterator,
    /// body 首指令偏移（列表块失败时从这里继续）。
    pub(crate) body_offset: usize,
}

pub struct QuickPlan {
    /// **W5-1**：按码元偏移预解码的指令（`co_code`/`dis` 不变；缺项回落 Decoder）。
    pub(crate) decoded: Vec<Option<crate::decode::Instruction>>,
    pub(crate) entries: Vec<Option<QuickFused>>,
    pub(crate) blocks: Vec<Option<QuickBlock>>,
    pub(crate) attr_slots: Vec<core::cell::Cell<Option<AttrInline>>>,
    /// **W10**：二路属性 IC（a/b 多态对象交替不再抖动）。
    pub(crate) attr_slots_alt: Vec<core::cell::Cell<Option<AttrInline>>>,
    pub(crate) global_slots: Vec<core::cell::Cell<Option<GlobalInline>>>,
    pub(crate) has_any: bool,
    pub(crate) hits: core::cell::Cell<u64>,
}

/// **W5-8**：每个 code object 只算一次的 localsplus 布局（帧共享，不再逐帧 clone）。
/// **W5-9**：帧的 locals/stack/cells 缓冲池（每个 code object 自己的、有界）。
#[doc(hidden)]
#[derive(Default)]
pub struct FrameBuffers {
    locals: Vec<Vec<Option<NonNull<Header>>>>,
    stack: Vec<Vec<NonNull<Header>>>,
    cells: Vec<Vec<Option<NonNull<Header>>>>,
    /// **W10**：简单访问器函数的预分类（一次）。
    simple_leaf: core::cell::OnceCell<Option<SimpleLeaf>>,
}

/// **W10**：可由调用点直接执行、无需建帧的简单叶子函数。
#[derive(Clone, Copy)]
pub(crate) enum SimpleLeaf {
    /// `return obj.attr`（一个参数）。
    AttrGet { local: usize, name_index: usize, attr_offset: usize },
    /// `return GLOBAL`（零参数）。
    GlobalGet { name_index: usize },
    /// `return self.a + self.b`（绑定方法）。
    SelfAttrAdd {
        first_name: usize,
        first_offset: usize,
        second_name: usize,
        second_offset: usize,
    },
    /// `self.a = v1; self.b = v2; return None`（两字段 `__init__`）。
    SelfAttrSet2 {
        first_name: usize,
        first_offset: usize,
        first_value: SimpleValue,
        second_name: usize,
        second_offset: usize,
        second_value: SimpleValue,
    },
    /// `obj.attr = <常量/参数>`（一个或两个参数）。
    AttrSet {
        object_local: usize,
        value: SimpleValue,
        name_index: usize,
        attr_offset: usize,
    },
}

#[derive(Clone, Copy)]
pub(crate) enum SimpleValue {
    Local(usize),
    Const(usize),
    Small(i64),
}

/// **W5-8**：code object 的不可变 localsplus 布局（帧共享）。
#[doc(hidden)]
pub struct CodeLayout {
    pub(crate) kinds: Vec<SlotKind>,
    pub(crate) slot_to_cell: Vec<Option<usize>>,
}

py_object! {
    /// `BC-42`：帧持有它；`BC-4` 的 Python 层可见属性随后补齐。
    pub struct CodeObject {
        /// *占位*：最终是 `str` 对象（`co_name`）。
        name: &'static str,
        /// `BC-4`：`co_qualname`（*临时*：Rust 字符串，Python 可见的是 `str`）。
        qualname: String,
        /// `BC-4`：`co_filename`（*临时*：同上）。
        filename: String,
        /// `BC-4`：`co_firstlineno`。
        firstlineno: usize,
        /// `BC-43`：值栈上界（`co_stacksize`）。
        stacksize: usize,
        /// `BC-42`／`BC-44`：局部槽数（`co_nlocals`）。
        nlocals: usize,
        /// `BC-4`：位置参数个数（`co_argcount`，含仅位置参数）。
        argcount: usize,
        /// `BC-4`：仅位置参数个数（`co_posonlyargcount`）。
        posonlyargcount: usize,
        /// `BC-4`：仅关键字参数个数（`co_kwonlyargcount`）。
        kwonlyargcount: usize,
        /// `BC-4`：标志位（`co_flags`）。**只**用到位 4／8（`CO_VARARGS`／`CO_VARKEYWORDS`，实测值 4／8）。
        flags: u32,
        /// `BC-4`：局部名表（`co_varnames`）。*临时*：内部用 Rust 字符串，
        /// Python 可见的 `tuple[str]` 随 `getattr` 槽位再接。
        varnames: Vec<String>,
        /// `BC-4`：全局／属性名表（`co_names`）。`LOAD_ATTR` 一族的 oparg 是它的下标。
        names: Vec<String>,
        /// `BC-45`：cell 变量名（`co_cellvars`）。
        ///
        /// **单独存**，不能从 `co_varnames` 推：实测参照实现的
        /// `co_varnames` 只含**局部**（`('a', 'inner')`），而 `co_cellvars` 是 `('a', 'b')`
        /// ——3.11+ 内部用 `co_localsplusnames`，三个属性是它的投影。
        cellvars: Vec<String>,
        /// `BC-45`：free 变量名（`co_freevars`）。
        freevars: Vec<String>,
        /// `BC-33`：码元字节串，**每码元 2 字节**（`opcode: u8` ＋ `oparg: u8`）。
        code: Vec<u8>,
        /// `BC-54`：异常表字节串（base-64 varint，`dis._parse_exception_table` 会原样解析它）。
        /// 本层只**保存**；解析与游标推进随执行器补。
        exceptiontable: Vec<u8>,
        /// `BC-4`：常量表（`co_consts`）。**裸引用**（`OM-40`）：只在 `clear`／`traverse` 里释放。
        consts: Vec<Option<NonNull<Header>>>,
        /// **`BC-18` 的位置表**：与指令一一对应（起始行／结束行／起始列／结束列）。
        /// 由编译器产出（`crate::compile`），空表表示"这份 code object 没有位置信息"。
        /// **`BC-4` 扩**：每项可空（合成指令的四个元素都是 `None`）。
        positions: Vec<(Option<u32>, Option<u32>, Option<u32>, Option<u32>)>,
        /// **W4a-1**：lazy 私有执行计划（不改变 `co_code`/`dis`）。
        quickening: RefCell<Option<QuickPlan>>,
        {
            /// **W5-8**：localsplus 布局，只算一次、帧共享。
            layout: core::cell::OnceCell<CodeLayout>,
            /// **W5-9**：空闲的帧缓冲（清空后的 Vec，复用容量）。
            frame_buffers: RefCell<FrameBuffers>,
        }
    }
}

impl CodeObject {
    /// **W10**：简单访问器分类（一次扫描）。
    pub(crate) fn simple_leaf(&self) -> Option<SimpleLeaf> {
        *self.frame_buffers.borrow().simple_leaf.get_or_init(|| classify_simple_leaf(self))
    }

    /// 注册这个类型时的槽位表：常量表会持有对象引用，因此要 `traverse`／`clear`
    /// （`OM-12`：code object 经常量表可能与别的对象成环）；
    /// 属性走 `OM-11` 的 `getattr` 槽（`BC-4` 的 `co_*` 是**计算型**属性，不是字典常量）。
    pub fn slots() -> Slots {
        Slots::new(Self::dealloc)
            .with_traverse(code_traverse)
            .with_clear(code_clear)
            .with_getattr(code_getattr)
            .with_repr(crate::builtin_objects::code_repr)
    }

    /// `co_name` 的占位。
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// `BC-4`：`co_qualname`。
    pub fn qualname(&self) -> &str {
        &self.qualname
    }

    /// `BC-4`：`co_filename`。
    pub fn filename(&self) -> &str {
        &self.filename
    }

    /// `BC-4`：`co_firstlineno`。
    pub fn firstlineno(&self) -> usize {
        self.firstlineno
    }

    /// `BC-43`：值栈上界。
    pub fn stacksize(&self) -> usize {
        self.stacksize
    }

    /// `BC-44`：局部槽数。
    pub fn nlocals(&self) -> usize {
        self.nlocals
    }

    /// `BC-4`：位置参数个数（含仅位置参数）。
    pub fn argcount(&self) -> usize {
        self.argcount
    }

    /// `BC-4`：仅位置参数个数。
    pub fn posonlyargcount(&self) -> usize {
        self.posonlyargcount
    }

    /// `BC-4`：仅关键字参数个数。
    pub fn kwonlyargcount(&self) -> usize {
        self.kwonlyargcount
    }

    /// `BC-4`：标志位。
    pub fn flags(&self) -> u32 {
        self.flags
    }

    /// `BC-4`：第 `index` 个名字表项（`co_names`）；`LOAD_ATTR` 一族按它找属性名。
    pub fn name_at(&self, index: usize) -> Option<&str> {
        self.names.get(index).map(String::as_str)
    }

    /// `BC-4`：`co_names` 条数（W4b-2c 的 GlobalInline 槽按名字下标分配）。
    pub fn name_count(&self) -> usize {
        self.names.len()
    }

    /// `BC-4`／**BC-56**：第 `slot` 个局部槽的名字（参数绑定按名字匹配关键字实参）。
    pub fn varname(&self, slot: usize) -> Option<&str> {
        self.varnames.get(slot).map(String::as_str)
    }

    /// `BC-56`：是否收多余位置实参（`CO_VARARGS`，实测 4）。
    pub fn has_varargs(&self) -> bool {
        self.flags & 0x04 != 0
    }

    /// `BC-56`：是否收未知关键字（`CO_VARKEYWORDS`，实测 8）。
    pub fn has_varkeywords(&self) -> bool {
        self.flags & 0x08 != 0
    }

    /// `BC-45`：cell 槽数。
    /// **localsplus 布局**（`co_localsplusnames` 的投影，3.11+）：`varnames` ＋
    /// **非形参**的 `cellvars`（形参 cell 复用它的 `varnames` 槽）＋ `freevars`。
    ///
    /// 一处真相：编译器发 `MAKE_CELL`／`*_DEREF`／闭包元组的 oparg、运行期翻译槽号，都按这条规则。
    pub fn localsplus_kinds(&self) -> Vec<SlotKind> {
        localsplus_kinds_from(self.nlocals(), &self.varnames, &self.cellvars, self.nfreevars())
    }

    /// 槽号 → `cells` 数组下标（`cellvars` 在前、`freevars` 在后）；非 cell／free 槽给 `None`。
    pub fn slot_to_cell_index(&self) -> Vec<Option<usize>> {
        let mut mapping: Vec<Option<usize>> = vec![None; self.nlocals()];
        let mut next = 0usize;
        for cell in self.cellvars() {
            match self.varnames.iter().position(|name| name == cell) {
                Some(index) => mapping[index] = Some(next),
                None => mapping.push(Some(next)),
            }
            next += 1;
        }
        for _ in 0..self.nfreevars() {
            mapping.push(Some(next));
            next += 1;
        }
        mapping
    }

    pub fn ncellvars(&self) -> usize {
        self.cellvars.len()
    }

    /// **W5-8**：布局缓存指针（首次调用时计算；帧持有 code 引用 ⇒ 地址稳定）。
    pub(crate) fn layout_ptr(&self) -> NonNull<CodeLayout> {
        let layout = self.layout.get_or_init(|| CodeLayout {
            kinds: self.localsplus_kinds(),
            slot_to_cell: self.slot_to_cell_index(),
        });
        NonNull::from(layout)
    }

    /// **W5-9**：取一个已清空的局部缓冲（容量复用）。
    pub(crate) fn take_frame_locals(&self, len: usize) -> Vec<Option<NonNull<Header>>> {
        let mut pool = self.frame_buffers.borrow_mut();
        let mut buffer = pool.locals.pop().unwrap_or_default();
        buffer.clear();
        buffer.resize(len, None);
        buffer
    }

    /// **W5-9**：取值栈缓冲（清空，保证容量 ≥ `capacity`）。
    pub(crate) fn take_frame_stack(&self, capacity: usize) -> Vec<NonNull<Header>> {
        let mut pool = self.frame_buffers.borrow_mut();
        let mut buffer = pool.stack.pop().unwrap_or_default();
        buffer.clear();
        if buffer.capacity() < capacity {
            buffer.reserve_exact(capacity - buffer.capacity());
        }
        buffer
    }

    /// **W5-9**：取 cell 缓冲。
    pub(crate) fn take_frame_cells(&self, len: usize) -> Vec<Option<NonNull<Header>>> {
        let mut pool = self.frame_buffers.borrow_mut();
        let mut buffer = pool.cells.pop().unwrap_or_default();
        buffer.clear();
        buffer.resize(len, None);
        buffer
    }

    /// **W5-9**：清空后归还缓冲；每类最多留 64 个，避免常驻内存无界。
    pub(crate) fn return_frame_buffers(
        &self,
        mut locals: Vec<Option<NonNull<Header>>>,
        mut stack: Vec<NonNull<Header>>,
        mut cells: Vec<Option<NonNull<Header>>>,
    ) {
        locals.clear();
        stack.clear();
        cells.clear();
        let mut pool = self.frame_buffers.borrow_mut();
        if pool.locals.len() < 64 {
            pool.locals.push(locals);
        }
        if pool.stack.len() < 64 {
            pool.stack.push(stack);
        }
        if pool.cells.len() < 64 {
            pool.cells.push(cells);
        }
    }

    /// `BC-45`：free 槽数。
    pub fn nfreevars(&self) -> usize {
        self.freevars.len()
    }

    /// `BC-45`：cell 变量名（`co_cellvars`）。
    pub fn cellvars(&self) -> &[String] {
        &self.cellvars
    }

    /// `BC-45`：free 变量名（`co_freevars`）。
    pub fn freevars(&self) -> &[String] {
        &self.freevars
    }

    /// **`BC-18`**：位置表（**借用**）。
    pub fn positions(&self) -> &[(Option<u32>, Option<u32>, Option<u32>, Option<u32>)] {
        &self.positions
    }

    /// `BC-33`：码元字节串（每码元 2 字节）。
    pub fn code(&self) -> &[u8] {
        &self.code
    }

    /// `BC-54`：异常表字节串（本层不解析）。
    pub fn exceptiontable(&self) -> &[u8] {
        &self.exceptiontable
    }

    /// `BC-33`：码元数（每码元 2 字节）。
    pub fn instruction_count(&self) -> usize {
        self.code.len() / 2
    }

    /// **W4b-1**：计划装好后**不再变更**（只 hit 计数用 Cell），返回稳定裸指针，
    /// 调用方在 code object 存活期间以共享借用读取；RefCell 只在安装时短暂借用。
    pub(crate) fn quick_plan_ptr(&self) -> Option<*const QuickPlan> {
        self.quickening
            .borrow()
            .as_ref()
            .map(|plan| plan as *const QuickPlan)
    }

    #[allow(dead_code)]
    pub(crate) fn attr_inline(&self, offset: usize) -> Option<AttrInline> {
        self.quickening
            .borrow()
            .as_ref()
            .and_then(|plan| plan.attr_slots.get(offset).and_then(|slot| slot.get()))
    }

    #[allow(dead_code)]
    pub(crate) fn set_attr_inline(&self, offset: usize, entry: AttrInline) {
        if let Some(plan) = self.quickening.borrow().as_ref() {
            if let Some(slot) = plan.attr_slots.get(offset) {
                slot.set(Some(entry));
            }
        }
    }

    pub(crate) fn quick_plan_ready(&self) -> bool {
        self.quickening.borrow().is_some()
    }

    pub(crate) fn install_quick_plan(&self, plan: QuickPlan) {
        *self.quickening.borrow_mut() = Some(plan);
    }





    /// `BC-4`：常量表条数（`co_consts` 的长度）。
    pub fn const_count(&self) -> usize {
        self.consts.len()
    }

    /// `BC-4`：取常量表里的一项（**借用**的裸引用；要持有请用 [`Instance::own`]）。
    pub fn constant(&self, index: usize) -> Option<NonNull<Header>> {
        self.consts.get(index).copied().flatten()
    }

    /// 写入一项常量：`value` 是**新引用**，返回被顶下来的旧引用（调用方负责释放）。
    pub fn set_constant(
        &mut self,
        index: usize,
        value: Option<NonNull<Header>>,
    ) -> Option<NonNull<Header>> {
        core::mem::replace(&mut self.consts[index], value)
    }
}

/// `BC-4` 的 `co_*` 属性（`OM-11` 的 `getattr` 槽）：**计算型**属性，返回**新引用**。
///
/// 已接线：`co_name`／`co_qualname`／`co_filename`／`co_firstlineno`／`co_argcount`／`co_posonlyargcount`／`co_kwonlyargcount`／`co_nlocals`／
/// `co_stacksize`／`co_flags`／`co_ncellvars`／`co_nfreevars`／`co_varnames`／`co_names`／`co_consts`。
/// **未接线**：`co_code`／`co_exceptiontable`（要 `bytes` 类型，`TS-42` 排在 M3+）、
/// `co_positions()`／`co_lines()`（要方法调用与 tuple 迭代，且要行号表）。
pub unsafe fn code_getattr(
    ptr: *mut Header,
    name: &str,
    instance: &Instance,
) -> Option<NonNull<Header>> {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let code = unsafe { &*ptr.cast::<CodeObject>() };
    let integer = |value: usize| Some(instance.new_int(value as i64));
    match name {
        "co_name" => Some(instance.new_str(code.name())),
        "co_qualname" => Some(instance.new_str(code.qualname())),
        "co_filename" => Some(instance.new_str(code.filename())),
        "co_firstlineno" => integer(code.firstlineno()),
        "co_argcount" => integer(code.argcount()),
        "co_posonlyargcount" => integer(code.posonlyargcount()),
        "co_kwonlyargcount" => integer(code.kwonlyargcount()),
        "co_nlocals" => integer(code.nlocals()),
        "co_stacksize" => integer(code.stacksize()),
        "co_flags" => integer(code.flags() as usize),
        "co_ncellvars" => integer(code.ncellvars()),
        "co_nfreevars" => integer(code.nfreevars()),
        "co_cellvars" => {
            Some(instance.new_tuple(
                code.cellvars()
                    .iter()
                    .map(|name| instance.new_str(name))
                    .collect(),
            ))
        }
        // `BC-18` 的两条**方法**（`co_positions()`／`co_lines()`）：交出**绑定方法**
        // 与生成器方法同一套做法（`LOAD_ATTR` 的取方法位会给 `(值, NULL)`）
        "co_positions" | "co_lines" => {
            let handler: crate::NativeFn = if name == "co_positions" {
                co_positions_native
            } else {
                co_lines_native
            };
            let native = instance.alloc(crate::BuiltinFunctionObject::new(
                instance.hot_type(HotId::BuiltinFunctionOrMethod)
                    .expect("引导期已登记"),
                "code",
                core::cell::Cell::new(handler),
            ));
            let native_raw = native.into_raw().cast::<Header>();
            // SAFETY: ptr 由槽位契约保证是本类型的存活对象，这里新增一份给方法对象。
            unsafe { instance.incref_object(ptr) };
            let bound = instance.alloc(crate::MethodObject::new(
                instance.hot_type(HotId::Method).expect("method 已登记"),
                native_raw,
                // SAFETY: 同上，ptr 非空。
                unsafe { NonNull::new_unchecked(ptr) },
            ));
            Some(bound.into_raw().cast::<Header>())
        }
        "co_freevars" => {
            Some(instance.new_tuple(
                code.freevars()
                    .iter()
                    .map(|name| instance.new_str(name))
                    .collect(),
            ))
        }
        "co_varnames" => {
            let items: Vec<NonNull<Header>> = (0..code.nlocals())
                .map(|slot| instance.new_str(code.varname(slot).unwrap_or("<unknown>")))
                .collect();
            Some(instance.new_tuple(items))
        }
        "co_names" => {
            let mut items: Vec<NonNull<Header>> = Vec::new();
            let mut index = 0;
            while let Some(entry) = code.name_at(index) {
                items.push(instance.new_str(entry));
                index += 1;
            }
            Some(instance.new_tuple(items))
        }
        "co_consts" => {
            let mut items: Vec<NonNull<Header>> = Vec::new();
            for index in 0..code.const_count() {
                match code.constant(index) {
                    Some(value) => {
                        // SAFETY: 常量由本对象持有，存活。
                        unsafe { instance.incref_object(value.as_ptr()) };
                        items.push(value);
                    }
                    None => {
                        let none = instance.singletons().none();
                        // SAFETY: 单例由实例持有。
                        unsafe { instance.incref_object(none.as_ptr()) };
                        items.push(none);
                    }
                }
            }
            Some(instance.new_tuple(items))
        }
        // **第 409 轮补**（task-17）：`co_code`／`co_exceptiontable` 是 `bytes`（`P1-12` 已落地 ✓）
        // —— `CodeObject.replace` 的抽例要读回替换后的值 ✓。
        "co_code" => Some(instance.new_bytes(code.code())),
        "co_exceptiontable" => Some(instance.new_bytes(code.exceptiontable())),
        // **`replace()`**（第 409 轮，task-17 ✓）：**仅关键字**，缺省＝原值，返回**新** code object ✓。
        "replace" => {
            let native = instance.alloc(crate::BuiltinFunctionObject::new(
                instance.hot_type(HotId::BuiltinFunctionOrMethod)
                    .expect("引导期已登记"),
                "code",
                core::cell::Cell::new(code_replace_native),
            ));
            let native_raw = native.into_raw().cast::<Header>();
            // SAFETY: ptr 由槽位契约保证是本类型的存活对象，这里新增一份给方法对象。
            unsafe { instance.incref_object(ptr) };
            let bound = instance.alloc(crate::MethodObject::new(
                instance.hot_type(HotId::Method).expect("method 已登记"),
                native_raw,
                // SAFETY: 同上，ptr 非空。
                unsafe { NonNull::new_unchecked(ptr) },
            ));
            Some(bound.into_raw().cast::<Header>())
        }
        _ => None,
    }
}

/// **`code.replace(**kwargs)`**（第 409 轮，task-17 ✓）：参照 `code.replace()` 的语义——
/// **仅关键字** ✓、缺省＝原值 ✓、返回**新** code object（原对象不动 ✓）。
///
/// 支持本层**已存**的字段：`co_name`／`co_qualname`／`co_filename`／`co_firstlineno`／
/// `co_argcount`／`co_posonlyargcount`／`co_kwonlyargcount`／`co_nlocals`／`co_stacksize`／
/// `co_flags`／`co_code`／`co_consts`／`co_names`／`co_varnames`／`co_freevars`／`co_cellvars`／
/// `co_exceptiontable`。
/// **如实登记的偏差** ✗：`co_linetable`／`co_weakref` 等本层**没有存**的字段不给（照参照的
/// "unexpected keyword" 文案报错 ✓ —— 参照是支持的）；极端的非法组合（如
/// `co_posonlyargcount > co_argcount`）参照偶发 `SystemError`，本层按普通校验报 `ValueError` ✓。
unsafe fn code_replace_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let code_ptr = bound.expect("replace 是绑定方法，必须有 self");
    // SAFETY: 槽位契约保证这是本实例里存活的 code object。
    let code = unsafe { &*code_ptr.as_ptr().cast::<CodeObject>() };
    if !args.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "replace() takes no positional arguments",
        ));
    }
    // 缺省＝原值
    let mut name = code.name().to_owned();
    let mut qualname = code.qualname().to_owned();
    let mut filename = code.filename().to_owned();
    let mut firstlineno = code.firstlineno();
    let mut stacksize = code.stacksize();
    let mut nlocals = code.nlocals();
    let mut argcount = code.argcount();
    let mut posonlyargcount = code.posonlyargcount();
    let mut kwonlyargcount = code.kwonlyargcount();
    let mut flags = code.flags();
    let mut varnames = code.varnames.clone();
    let mut names = code.names.clone();
    let mut cellvars = code.cellvars.clone();
    let mut freevars = code.freevars.clone();
    let mut bytecode = code.code().to_vec();
    let mut exceptiontable = code.exceptiontable().to_vec();
    // **常量表是裸引用**（`OM-40`）：新对象也要**自己持一份** ✓ ⇒ 原表的每项都 `retain` ✓
    // （否则两个 code object 共享同一份引用、各自 `clear` ⇒ 双释放 ✗，实测堆损坏 ✓）。
    let mut consts: Vec<Option<NonNull<Header>>> = code
        .consts
        .iter()
        .map(|slot| slot.map(|value| instance.retain(value)))
        .collect();
    let mut positions = code.positions().to_vec();
    for (key, value) in kwargs {
        let Some(field) = instance.text_of(*key) else {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "keywords must be strings",
            ));
        };
        match field {
            "co_name" => name = replace_string(instance, field, *value)?,
            "co_qualname" => qualname = replace_string(instance, field, *value)?,
            "co_filename" => filename = replace_string(instance, field, *value)?,
            "co_firstlineno" => {
                firstlineno = replace_positive(instance, field, *value)?;
            }
            "co_stacksize" => {
                // 参照实测：0 会归一到 **1**（`co_stacksize` 的最小值）✓
                stacksize = replace_positive(instance, field, *value)?.max(1);
            }
            "co_nlocals" => nlocals = replace_positive(instance, field, *value)?,
            "co_argcount" => argcount = replace_positive(instance, field, *value)?,
            "co_posonlyargcount" => {
                posonlyargcount = replace_positive(instance, field, *value)?;
            }
            "co_kwonlyargcount" => {
                kwonlyargcount = replace_positive(instance, field, *value)?;
            }
            "co_flags" => flags = replace_positive(instance, field, *value)? as u32,
            "co_code" => bytecode = replace_bytes(instance, field, *value)?,
            "co_exceptiontable" => exceptiontable = replace_bytes(instance, field, *value)?,
            // **`co_linetable`**（round 240）：本层不存行表（存的是逐指令 `positions` ✓）；
            // 参照的 `code.replace(co_linetable=b'')` 语义是"清掉位置信息" ⇒ 这里照做：
            // **空字节串** ⇒ 每条指令的位置全 `None` ✓（`dis`／`co_positions()` 都给 `None` ✓）；
            // 非空则**接受但忽略**（本层没有行表编码器 ✗，如实登记 ✓，别报 unexpected keyword ✗）。
            "co_linetable" => {
                let table = replace_bytes(instance, field, *value)?;
                if table.is_empty() {
                    let instruction_count = positions.len();
                    positions = vec![(None, None, None, None); instruction_count];
                }
            }
            "co_varnames" => varnames = replace_names(instance, field, *value)?,
            "co_names" => names = replace_names(instance, field, *value)?,
            "co_cellvars" => cellvars = replace_names(instance, field, *value)?,
            "co_freevars" => freevars = replace_names(instance, field, *value)?,
            "co_consts" => {
                let Some(items) = instance.tuple_items(*value) else {
                    let kind = instance.type_name(instance.type_of(*value));
                    return Err(instance.raise_builtin_error(
                        "TypeError",
                        &format!("replace() argument 'co_consts' must be tuple, not {kind}"),
                    ));
                };
                consts = items
                    .into_iter()
                    .map(|item| Some(instance.retain(item)))
                    .collect();
            }
            other => {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("replace() got an unexpected keyword argument '{other}'"),
                ));
            }
        }
    }
    // **跨字段校验**（照参照 `code_replace` 的顺序与文案 ✓，实测顺序如下 ✓）：
    // ① 形参装不下（按 **co_varnames 的长度**判，不是 nlocals ✗）⇒ `co_varnames is too small`；
    // ② 再核对 `co_nlocals == len(co_varnames)`。
    // 实测佐证：`co.replace(co_varnames=("only",))`（argcount=2、len=1）报"too small"✗，
    // 而 `co_varnames=("x","y")`（argcount=2、len=2）报"nlocals != len"；顺序反过来就对不上 ✓。
    let fits = argcount <= varnames.len();
    let kwonly_fits = argcount
        .checked_add(kwonlyargcount)
        .is_some_and(|total| total <= varnames.len());
    if !fits || posonlyargcount > argcount || !kwonly_fits {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "code: co_varnames is too small",
        ));
    }
    if nlocals != varnames.len() {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "code: co_nlocals != len(co_varnames)",
        ));
    }
    let code_type = instance.hot_type(HotId::CodeObject)
        .expect("CodeObject 在引导期已登记");
    // `co_name` 内部是 `&'static str`（历史形态 ✗）⇒ 替换时泄露一份（与 `instantiate` 同款 ✓）
    let static_name: &'static str = Box::leak(name.into_boxed_str());
    Ok(instance
        .alloc(CodeObject::new(
            code_type,
            static_name,
            qualname,
            filename,
            firstlineno,
            stacksize,
            nlocals,
            argcount,
            posonlyargcount,
            kwonlyargcount,
            flags,
            varnames,
            names,
            cellvars,
            freevars,
            bytecode,
            exceptiontable,
            consts,
            positions,
        core::cell::RefCell::new(None)))
        .into_raw()
        .cast::<Header>())
}

/// `replace()` 的一个 **str** 关键字实参（错误文案照参照 ✓）。
fn replace_string(
    instance: &Instance,
    field: &str,
    value: NonNull<Header>,
) -> Result<String, crate::ExecError> {
    match instance.text_of(value) {
        Some(text) => Ok(text.to_owned()),
        None => {
            let kind = instance.type_name(instance.type_of(value));
            Err(instance.raise_builtin_error(
                "TypeError",
                &format!("replace() argument '{field}' must be str, not {kind}"),
            ))
        }
    }
}

/// `replace()` 的一个 **bytes** 关键字实参。
fn replace_bytes(
    instance: &Instance,
    field: &str,
    value: NonNull<Header>,
) -> Result<Vec<u8>, crate::ExecError> {
    match instance.bytes_value(value) {
        Some(bytes) => Ok(bytes.to_vec()),
        None => {
            let kind = instance.type_name(instance.type_of(value));
            Err(instance.raise_builtin_error(
                "TypeError",
                &format!("replace() argument '{field}' must be bytes, not {kind}"),
            ))
        }
    }
}

/// `replace()` 的一个**非负整数**关键字实参（文案照参照：类型错 `'x' object cannot be
/// interpreted as an integer`／负数 `… must be a positive integer`／超 C int `OverflowError`）。
fn replace_positive(
    instance: &Instance,
    field: &str,
    value: NonNull<Header>,
) -> Result<usize, crate::ExecError> {
    let Some(number) = instance.int_of(value) else {
        let kind = instance.type_name(instance.type_of(value));
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("'{kind}' object cannot be interpreted as an integer"),
        ));
    };
    let Some(number) = number.to_i64() else {
        return Err(instance.raise_builtin_error(
            "OverflowError",
            "Python int too large to convert to C int",
        ));
    };
    if number > i64::from(i32::MAX) {
        return Err(instance.raise_builtin_error(
            "OverflowError",
            "Python int too large to convert to C int",
        ));
    }
    if number < 0 {
        return Err(instance.raise_builtin_error(
            "ValueError",
            &format!("{field} must be a positive integer"),
        ));
    }
    Ok(number as usize)
}

/// `replace()` 的一个 **tuple[str]** 关键字实参（元素非 str ⇒ 参照的 `SystemError` 原文 ✓）。
fn replace_names(
    instance: &Instance,
    field: &str,
    value: NonNull<Header>,
) -> Result<Vec<String>, crate::ExecError> {
    let Some(items) = instance.tuple_items(value) else {
        let kind = instance.type_name(instance.type_of(value));
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("replace() argument '{field}' must be tuple, not {kind}"),
        ));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match instance.text_of(item) {
            Some(text) => out.push(text.to_owned()),
            None => {
                return Err(instance.raise_builtin_error(
                    "SystemError",
                    "non-string found in code slot",
                ))
            }
        }
    }
    Ok(out)
}

/// `co_positions()`：交出**迭代器**，逐条给 `(起始行, 结束行, 起始列, 结束列)`。
unsafe fn co_positions_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let code = bound.expect("co_positions 是绑定方法，必须有 self");
    // SAFETY: 槽位契约保证这是本实例里存活的 code object。
    let object = unsafe { &*code.as_ptr().cast::<CodeObject>() };
    let mut items: Vec<NonNull<Header>> = Vec::with_capacity(object.positions().len());
    for (line_start, line_end, col_start, col_end) in object.positions() {
        // **`BC-4` 扩**：缺失 → `None`（**不得**用哨兵数值）
        let element = |value: &Option<u32>| match value {
            Some(value) => instance.new_int(i64::from(*value)),
            None => instance.new_none(),
        };
        let tuple = instance.new_tuple(vec![
            element(line_start),
            element(line_end),
            element(col_start),
            element(col_end),
        ]);
        items.push(tuple);
    }
    let list = instance.new_list(items);
    Ok(iterator_over(instance, list))
}

/// `co_lines()`：交出**迭代器**，逐段给 `(起始字节偏移, 结束字节偏移, 行号)`。
///
/// 分段口径实测：**相邻且行首行相同的指令合为一段**，最后一段的结束是**整个代码段的字节长度**
/// （`x = 1` ⇒ `[(0, 2, 0), (2, 10, 1)]`）。
unsafe fn co_lines_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let code = bound.expect("co_lines 是绑定方法，必须有 self");
    // SAFETY: 同上。
    let object = unsafe { &*code.as_ptr().cast::<CodeObject>() };
    // 每条指令的字节偏移（位置表与指令一一对应）
    let mut offsets: Vec<u32> = Vec::new();
    let mut decoder = crate::decode::Decoder::new(object.code());
    while let Some(instruction) = decoder.next_instruction().map_err(|_| {
        crate::ExecError::Unsupported {
            opcode: 0,
            what: "co_lines：码元解不动",
        }
    })? {
        offsets.push((instruction.offset * 2) as u32);
    }
    let total = object.code().len() as u32;
    let mut items: Vec<NonNull<Header>> = Vec::new();
    let mut index = 0usize;
    while index < object.positions().len() {
        // **`co_code` 可被 `replace()` 换成任意字节**（第 409 轮）：位置表与指令数可能对不上 ✗
        // ⇒ 越界就收尾（不 panic ✗）。
        let Some(&start) = offsets.get(index) else {
            break;
        };
        let line = object.positions()[index].0;
        let mut next = index + 1;
        while next < object.positions().len() && object.positions()[next].0 == line {
            next += 1;
        }
        let end = offsets.get(next).copied().unwrap_or(total);
        items.push(instance.new_tuple(vec![
            instance.new_int(i64::from(start)),
            instance.new_int(i64::from(end)),
            // **`BC-4` 扩**：没有行号的指令（合成指令）交 `None`（参照的 `co_lines()` 也是这样）
            match line {
                Some(line) => instance.new_int(i64::from(line)),
                None => instance.new_none(),
            },
        ]));
        index = next;
    }
    let list = instance.new_list(items);
    Ok(iterator_over(instance, list))
}

/// 把一个可迭代容器包成迭代器对象（**新引用**）。
fn iterator_over(instance: &Instance, container: NonNull<Header>) -> NonNull<Header> {
    // 迭代器类型照探测表取（`TS-42` 的 M2）；容器是 `list` ⇒ 用 `list_iterator`
    let iterator_type = instance
        .hot_type(HotId::ListIterator)
        .or_else(|| instance.hot_type(HotId::TupleIterator))
        .unwrap_or_else(|| instance.type_of(container));
    instance
        .alloc(crate::IteratorObject::new(
            iterator_type,
            container,
            core::cell::Cell::new(0),
        ))
        .into_raw()
        .cast::<Header>()
}

/// `OM-40`：列出常量表里的引用。
unsafe fn code_traverse(ptr: *mut Header, visit: &mut dyn FnMut(*mut Header)) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let code = unsafe { &*ptr.cast::<CodeObject>() };
    for slot in &code.consts {
        if let Some(value) = slot {
            visit(value.as_ptr());
        }
    }
}

/// `OM-40`／`OM-20` ②：交出并释放常量表里的引用。
unsafe fn code_clear(ptr: *mut Header, instance: &Instance) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let code = unsafe { &*ptr.cast::<CodeObject>() };
    for slot in &code.consts {
        if let Some(value) = slot {
            // SAFETY: 该引用由本对象持有，这里交还一份。
            unsafe { instance.release_object(value.as_ptr()) };
        }
    }
}

/// localsplus 槽的种类（`co_localsplusnames` 的投影，3.11+）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SlotKind {
    /// 普通局部槽。
    Local,
    /// cell 槽（`MAKE_CELL` 之后槽里放的是 cell 对象）。
    Cell,
    /// 自由变量槽（建帧时由函数的闭包装入）。
    Free,
}


fn classify_simple_leaf(code: &CodeObject) -> Option<SimpleLeaf> {
    let get = |name: &str| crate::opcode::opcode(name).map(|op| op as u8).unwrap_or(255);
    let resume = get("RESUME");
    let load_fast = get("LOAD_FAST");
    let load_borrow = get("LOAD_FAST_BORROW");
    let load_check = get("LOAD_FAST_CHECK");
    let load_const = get("LOAD_CONST");
    let load_small = get("LOAD_SMALL_INT");
    let load_global = get("LOAD_GLOBAL");
    let load_attr = get("LOAD_ATTR");
    let store_attr = get("STORE_ATTR");
    let ret = get("RETURN_VALUE");
    let mut decoder = crate::decode::Decoder::new(code.code());
    let mut ops: Vec<(u8, usize, usize)> = Vec::with_capacity(6);
    while let Ok(Some(instruction)) = decoder.next_instruction() {
        ops.push((instruction.opcode, instruction.oparg as usize, instruction.offset));
        if ops.len() > 8 {
            return None;
        }
    }
    let first = ops.first()?;
    if first.0 != resume {
        return None;
    }
    // return obj.attr
    if ops.len() == 4
        && matches!(ops[1].0, op if op == load_fast || op == load_borrow || op == load_check)
        && ops[2].0 == load_attr
        && ops[2].1 & 1 == 0
        && ops[3].0 == ret
    {
        return Some(SimpleLeaf::AttrGet {
            local: ops[1].1,
            name_index: ops[2].1 >> 1,
            attr_offset: ops[2].2,
        });
    }
    // return GLOBAL
    if ops.len() == 3 && ops[1].0 == load_global && ops[1].1 & 1 == 0 && ops[2].0 == ret {
        return Some(SimpleLeaf::GlobalGet {
            name_index: ops[1].1 >> 1,
        });
    }
    // return self.a + self.b
    let binary_op = get("BINARY_OP");
    if ops.len() == 7
        && matches!(ops[1].0, op if op == load_fast || op == load_borrow || op == load_check)
        && ops[1].1 == 0
        && ops[2].0 == load_attr
        && ops[2].1 & 1 == 0
        && matches!(ops[3].0, op if op == load_fast || op == load_borrow || op == load_check)
        && ops[3].1 == 0
        && ops[4].0 == load_attr
        && ops[4].1 & 1 == 0
        && ops[5].0 == binary_op
        && ops[5].1 == 0
        && ops[6].0 == ret
    {
        return Some(SimpleLeaf::SelfAttrAdd {
            first_name: ops[2].1 >> 1,
            first_offset: ops[2].2,
            second_name: ops[4].1 >> 1,
            second_offset: ops[4].2,
        });
    }

    // self.a = v1; self.b = v2; return None（编译器把两次 load 融成一条）
    let load_pair = get("LOAD_FAST_BORROW_LOAD_FAST_BORROW");
    if ops.len() == 7
        && ops[1].0 == load_pair
        && (ops[1].1 & 15) == 0
        && ops[2].0 == store_attr
        && ops[3].0 == load_pair
        && (ops[3].1 & 15) == 0
        && ops[4].0 == store_attr
        && ops[5].0 == load_const
        && ops[6].0 == ret
    {
        return Some(SimpleLeaf::SelfAttrSet2 {
            first_name: ops[2].1,
            first_offset: ops[2].2,
            first_value: SimpleValue::Local(ops[1].1 >> 4),
            second_name: ops[4].1,
            second_offset: ops[4].2,
            second_value: SimpleValue::Local(ops[3].1 >> 4),
        });
    }

    // self.a = v1; self.b = v2; return None（非融合形态）
    let is_value_load = |op: u8| {
        op == load_small || op == load_const || op == load_fast || op == load_borrow || op == load_check
    };
    let value_of = |op: u8, arg: usize| -> Option<SimpleValue> {
        if op == load_small { Some(SimpleValue::Small(arg as i64)) }
        else if op == load_const { Some(SimpleValue::Const(arg)) }
        else if op == load_fast || op == load_borrow || op == load_check { Some(SimpleValue::Local(arg)) }
        else { None }
    };
    if ops.len() == 9
        && is_value_load(ops[1].0)
        && ops[2].0 == load_borrow
        && ops[2].1 == 0
        && ops[3].0 == store_attr
        && is_value_load(ops[4].0)
        && ops[5].0 == load_borrow
        && ops[5].1 == 0
        && ops[6].0 == store_attr
        && ops[7].0 == load_const
        && ops[8].0 == ret
    {
        if let (Some(first_value), Some(second_value)) =
            (value_of(ops[1].0, ops[1].1), value_of(ops[4].0, ops[4].1))
        {
            return Some(SimpleLeaf::SelfAttrSet2 {
                first_name: ops[3].1,
                first_offset: ops[3].2,
                first_value,
                second_name: ops[6].1,
                second_offset: ops[6].2,
                second_value,
            });
        }
    }

    // obj.attr = value; return None（编译器把 value 先压栈，再压 object）
    if ops.len() >= 6 && ops.len() <= 7 {
        let is_fast = |op: u8| op == load_fast || op == load_borrow || op == load_check;
        let value_at = |op: u8, arg: usize| -> Option<(SimpleValue, bool)> {
            if op == load_small {
                Some((SimpleValue::Small(arg as i64), false))
            } else if op == load_const {
                Some((SimpleValue::Const(arg), false))
            } else if is_fast(op) {
                Some((SimpleValue::Local(arg), true))
            } else {
                None
            }
        };
        let mut index = 1usize;
        // 先试 value → object（实测 set_x 的形态）。
        let (value, object_local) = if let Some((value, _arg)) =
            value_at(ops[index].0, ops[index].1)
        {
            if is_fast(ops[index + 1].0) {
                (value, ops[index + 1].1)
            } else {
                return None;
            }
        } else {
            return None;
        };
        index += 2;
        if ops[index].0 != store_attr {
            return None;
        }
        let name_index = ops[index].1;
        let attr_offset = ops[index].2;
        index += 1;
        if ops[index].0 != load_const {
            return None;
        }
        index += 1;
        if ops[index].0 != ret || index + 1 != ops.len() {
            return None;
        }
        return Some(SimpleLeaf::AttrSet {
            object_local,
            value,
            name_index,
            attr_offset,
        });
    }
    None
}
