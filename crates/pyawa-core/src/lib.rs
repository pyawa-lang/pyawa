// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pyawa VM 核心：实例、对象模型、帧、字节码解释器、编译管线。
//!
//! **模块与落地状态**（原先挂在本文件头部的 2133 行 `//!` ✗）见
//! [`docs/CORE-MODULES.md`](../../docs/CORE-MODULES.md) ✓ —— 一处真相 ✓。
//! 归属规格与硬约束见 `docs/REQUIREMENTS.md`／`docs/DESIGN.md`／`docs/CONSTRAINTS.md`；
//! 编号（`OM-n`／`BC-n`／`TS-n`…）的出处见 `docs/SPEC-INDEX.md` ✓。

#![deny(unsafe_op_in_unsafe_fn)]

// **`dict.fromkeys`** ✓（第 184 轮）：实现在 core（要看容器内部 ✓）⇒ 从根**再导出** ✓ ——
// `builtin_objects` 是**私有模块** ✗，stdlib 直接调不到 ✓（与 `weakref_new` 同一个教训 ✓）。
pub use builtin::context::locals_native;
pub use builtin::dict::dict_fromkeys_native;
pub use builtin::object::object_dir_native;
pub use builtin::object::object_comparison_not_implemented_native;
pub use builtin::object::object_getstate_native;
pub use builtin::object::object_reduce_native;
pub use builtin::object::object_sizeof_native;
pub use builtin::object::object_init_native;
// **`builtins.compile()`**（task-43）：stdlib 的 `compile` 注册与 `exec`/`eval` 的 code 对象分支用它。
pub use builtin::compile::{
    compile_native, eval_code_public, eval_source_public, exec_code_public, implicit_namespaces,
    is_code_object,
};
pub use builtin::dict::dict_init_native;
pub use builtin::object::object_text_native;
pub use builtin_objects::str_method_native;
pub use builtin_objects::key_store::{keyed, KeyContinuation, KeyStore, SortEpilogue};
pub use builtin::typing::{
    build_typing_types, generic_init_subclass_native, idfunc_native, make_function,
    no_default_singleton, placeholder_type, typevar_new_kwargs, PLACEHOLDER_NAMES,
};
pub use builtin::defaultdict::build_defaultdict_type;
// **数据类型自己的 `__new__`**（task-21 G2 ✓）：stdlib 的 `builtins` 安装处要按类型挂上 ✓。
pub use builtin_objects::{
    bytes_dunder_new, data_dunder_repr_native, data_dunder_str_native, dict_dunder_new,
    float_dunder_new, int_dunder_new, is_default_new, list_dunder_new, set_dunder_new,
    str_dunder_new, tuple_new_native,
};
pub use builtin::function::function_descriptor_get;
pub use builtin_objects::weakref_dunder_new;
/// **Unicode 大小写映射**（`tools/gen_unicode.py` 生成；`P3-42` round 44）。
pub mod unicode_case;
pub use builtin_objects::{
    weakref_hash_state, weakref_key_hash_state, weakref_state, weakref_store_hash,
    weakref_store_key_hash, weakref_target,
};
pub use builtin_objects::reversed_new;
/// **内建 `iter`／`reversed` 函数对象的引导期缓存**（round 232；`it.__reduce__()` 用 ✓）。
pub use builtin_objects::cache_builtin_iterator_function;
pub use builtin_objects::zip_new;
pub use builtin_objects::dir_new;
pub use builtin_objects::enumerate_new;
pub use builtin_objects::getframe_native;
pub use builtin_objects::getframemodulename_native;
pub use builtin_objects::super_new;
pub use builtin_objects::type_new_native;
pub use classes::build_class_from_parts;
pub use builtin::object::object_new_native;
pub use builtin::property::property_descriptor_get;
pub use executor::raise_object_public;
pub use executor::protocol::instance_attribute_delete;
pub use builtin::thread::thread_allocate_lock_native;
pub use builtin::thread::thread_get_ident_native;
pub use builtin::function::function_code_native;
pub use builtin::function::function_globals_native;
mod diag;
/// **B 引用账本**（task-16）：`ExecError::Raised` 生成/移交/消费诊断（`PYAWA_GC_LOG=4`，默认零成本）。
pub(crate) mod error_ledger;
/// **RAII 异常引用守卫**（阶段 2/A）：`ExecError::Raised`/`pending` 旧值的所有权由 Drop 兜底。
pub mod raise_guard;
pub use raise_guard::{PendingRef, RaiseRef};
/// **内部集合的快速哈希**（round 248 性能，A2-3）：见模块文档。
pub(crate) mod fast_hash;
pub mod argdecode;
pub mod bigint;
pub mod host_env;
/// **WTF-8 编解码**（P3-38 S1）：允许孤立代理的 UTF-8 超集；供 `str` 存储迁移（S2）复用。
pub mod wtf8;
mod builtin;
mod builtin_objects;
mod call_edge;
mod cell;
mod classes;
mod code;
pub mod compile;
/// **TS 注解表达式的语法模型**（`SPEC-type-system.md` §16 的 `TS-52`；M1/M2）。
pub mod type_expr;
pub mod protocols;
pub use type_expr::{
    evaluate_type_expression, resolve_type_expr, ResolveError, ResolveScope, SemanticType,
    TypeAnnotationError, TypeExpr,
};
/// **`_tokenize` 的词法底层** ✓（task-19 ✓，一处真相：就是编译器的词法器 ✓）。
pub use compile::lexer::{python_tokens, PythonToken, PythonTokenKind};
pub mod builtin_types;
pub mod decode;
pub mod executor;
mod format;
pub mod flags;
mod frame;
mod header;
mod instance;
mod macros;
pub mod opcode;
/// **`.pyac` 的纯编解码**（`IM-18`…`IM-21`；路径/IO/陈旧判定在 `pyawa-runtime`）
pub mod pyac;
pub mod opcode_metadata;
mod refcount;
mod singleton;
mod type_object;
mod unicode_names;
mod value;
/// **值栈标签字**（B Phase1）：`None`／bool／小整数内联，见 `value_tag.rs`。
pub(crate) mod value_tag;
pub use value_tag::TaggedValue;

pub use builtin_objects::{
    free_fixed_layout, python_level_finalize, AttributeObject, BoolObject, DictObject,
    ExceptionObject, FloatObject, FunctionObject, BuiltinFunctionObject, GeneratorObject,
    IntObject, IteratorObject, ListObject, MethodObject, NativeFn, NoneObject, NullObject,
    PlainObject, SetObject, StrObject, TupleObject,
};
pub use cell::CellObject;
pub use code::{code_getattr, CodeObject};
pub use executor::{mounted_instance_dict, 
    attribute_read, attribute_write, call_value, execute, subscript_read, subscript_write,
    values_equal_public, ExecError, ExecOutcome,
};
pub use format::repr_float;
pub use format::SpecError;
pub use frame::{line_at, Frame, FrameError};
pub use header::{Header, PyObject, HEADER_SIZE_BYTES};
pub use instance::{Instance, INT_MAX_STR_DIGITS_DEFAULT, INT_MAX_STR_DIGITS_THRESHOLD, CapabilityCallError};
pub(crate) use instance::HotId;
pub use refcount::{Borrowed, Owned, PyRef};
pub use singleton::{Singletons, SMALL_INT_MAX, SMALL_INT_MIN};
pub use instance::{HostObjectAwait, HostObjectAwaitCancel, HostObjectGetAttr, HostObjectOps, HostObjectSetAttr};
pub use protocols::{ProtocolCase, PROTOCOL_CASES};
pub use type_object::{
    HostDealloc, HostTraverse, HostVisit, Slots, TypeObject, GENERIC_ALLOCATION,
    HAS_INSTANCE_DICT,
};
pub use value::Value;

/// `_contextvars.copy_context()` 的实现入口（第 332 轮；stdlib 的模块要用 ✓）。
pub use builtin_objects::new_classmethod;

/// **AST 解析回调**（round 86）：`compile(..., PyCF_ONLY_AST)` 交给 `_ast` 模块登记的实现 ✓
/// （core 不依赖 stdlib：由 stdlib 在引导期把函数指针登记进实例 ✓）。
pub type AstParserFn =
    fn(&crate::Instance, &str, &str)
        -> Result<core::ptr::NonNull<crate::Header>, crate::ExecError>;

/// **ADR-006**／`docs/DESIGN-JIT.md` §4.2（接缝槽 1 的类型）：JIT 的**一次进出**。
///
/// 签名刻意只给三样东西 —— 实例、这份 code、这一帧 —— 返回值有三态
/// （[`JitOutcome`]：整帧完成／回落／调用抛异常）。**不给** JIT 改 ip／值栈的权限：要么整帧算完交回值，
/// 要么什么都不做让解释器照旧走，这样"哪些帧由 JIT 负责"永远只有一个是非判断。
pub type JitEntryFn =
    for<'a> fn(&'a crate::Instance, &crate::CodeObject, &crate::Frame) -> JitOutcome<'a>;

/// JIT 一次进出的**全部**结果。
///
/// `DESIGN-JIT` §4.3：`Compiled` 意味着**整个** `CodeObject` 已经跑完、返回值在这里；
/// `Fallback` 意味着 JIT 没接这一帧，解释器从当前状态继续；`Raised` 意味着帧里的尾调用
/// 抛了异常，异常已保活，**不得**再回落重跑（否则副作用会重复）。
/// **第二层 JIT**：整帧失败后，解释器在循环回边处尝试加速一个热循环区域。
///
/// 与 [`JitEntryFn`] 不同，区域执行**允许**写回局部值并改变 PC；但只允许在
/// `Completed` 时提交，`Fallback` 必须保持帧原样。JIT 负责保证区域无外部副作用。
pub type JitRegionFn =
    for<'a> fn(&'a crate::Instance, &crate::CodeObject, &crate::Frame, usize) -> JitRegionOutcome<'a>;

/// 区域 JIT 的一次进出结果。
pub enum JitRegionOutcome<'a> {
    /// 区域执行成功：`pc` 是循环退出后的下一条指令；`locals` 是更新后的局部值
    /// （`Value` 为本次结果持有，由调用方写回 Frame 并释放旧值）。
    Completed {
        pc: usize,
        locals: Vec<(usize, crate::Value<'a>)>,
    },
    /// 这一区域的守卫未通过（或没有候选）；帧必须保持原样，解释器从循环头继续。
    Fallback,
    /// 区域里抛出了异常（未回落）。
    Raised(crate::ExecError),
}

pub enum JitOutcome<'a> {
    /// JIT 接管了整帧并给出了返回值（新引用，由调用方接手）。
    Compiled(crate::Value<'a>),
    /// 这一帧不归 JIT（不可编译、或编译单元的守卫没通过）⇒ 解释器照旧。
    Fallback,
    /// JIT 帧里的调用抛出了 Python 异常；异常已由调用 helper 保活，**不得**再回落重跑这一帧。
    Raised(crate::ExecError),
}
pub use builtin_objects::copy_context_value;
pub use builtin::thread::thread_handle_new;
pub use builtin::thread::{thread_handle_mark_done, thread_handle_getattr};
pub use builtin_objects::filter_new;
pub use builtin_objects::map_new;

pub use builtin::namespace::{build_simple_namespace_type, make_simple_namespace};

pub use builtin::deque::install_deque_init;
