// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Instance {
    /// 引导第 6 段（同文件原顺序搬入；跨段引用经 `type_named` 重新取）。
    pub(crate) fn  bootstrap_frame_singletons(&self) {
        let object_type = self.hot_type(HotId::Object).expect("object 已登记");

        // **Pyawa 专有**异常：`TypeBoundaryError`（`TS-12`：**必须**是 `TypeError` 的子类）。
        // 参照实现没有这个类 ⇒ 探测表（`TS-41`）里没有它，故与 `asend` 一样走
        // `alloc_type_raw` ＋ 显式登记基类，不混进"照表注册"那条路。
        let boundary_error_type = self.alloc_type_raw(
            "TypeBoundaryError",
            core::mem::size_of::<ExceptionObject>(),
            ExceptionObject::slots()
                .with_new(crate::builtin_objects::exception_new)
                .with_repr(crate::builtin_objects::exception_repr)
                .with_str(crate::builtin_objects::exception_str),
        );
        let type_error = self.hot_type(HotId::TypeError)
            .expect("TS-41：TypeError 在内建表里");
        assert!(
            self.register_bases(boundary_error_type, vec![type_error]).is_some(),
            "TS-12：TypeBoundaryError 的基类是 TypeError"
        );

        // **Pyawa 专有**异常：`TypeAssignmentError`（`TS-47`／`BC-65`：**必须**是 `TypeError`
        // 的子类；与边界的 `TypeBoundaryError`（`TS-12`）**同族、分工不同**）。
        // 与上一条同路：`alloc_type_raw` ＋ 显式登记基类，不混进"照表注册"那条路。
        let assignment_error_type = self.alloc_type_raw(
            "TypeAssignmentError",
            core::mem::size_of::<ExceptionObject>(),
            ExceptionObject::slots()
                .with_new(crate::builtin_objects::exception_new)
                .with_repr(crate::builtin_objects::exception_repr)
                .with_str(crate::builtin_objects::exception_str),
        );
        assert!(
            self.register_bases(assignment_error_type, vec![type_error]).is_some(),
            "TS-47：TypeAssignmentError 的基类是 TypeError"
        );

        // **`cell`**（`BC-45`）：cell 是**独立对象**（`GC_TRACKED`，经 traverse／clear 入链），
        // 但它在 `TS-42` 的探测表里挂在 `Ladder::Later`（Python 层可见性排后面）⇒ 引导期
        // **不会**自动注册。帧的 cell 槽与 `MAKE_CELL`／`LOAD_DEREF` 一族都要它存在，故在这里
        // 显式建一个（与 `TypeBoundaryError` 同一条路：`alloc_type_raw` ＋ 基类 `object`）。
        let cell_type = self.alloc_type_raw(
            "cell",
            core::mem::size_of::<crate::cell::CellObject>(),
            crate::cell::CellObject::slots(),
        );
        assert!(
            self.register_bases(cell_type, vec![object_type]).is_some(),
            "BC-45：cell 的基类是 object"
        );

        // **Pyawa 专有**的 `itertools.count` 迭代器类型（`SPEC-c-modules.md` §5.2.6）。
        // 参照实现里 `type(itertools.count())` 的 `__name__` 是 `count`；类型表里没有它
        // ⇒ 与 `TypeBoundaryError` 一样走 `alloc_type_raw`，基类 `object`。
        let count_type = self.alloc_type_raw(
            "count",
            core::mem::size_of::<crate::builtin_objects::CountIteratorObject>(),
            crate::builtin_objects::CountIteratorObject::slots()
                // **`__next__`／`__iter__` 属性面**（round 85）：`tokenize` 把
                // `_itertools.chain(...).__next__` 交给 C tokenizer ✓ ⇒ 内建迭代器都得有 ✓。
                .with_getattr(crate::builtin_objects::iterator_getattr),
        );
        assert!(
            self.register_bases(count_type, vec![object_type]).is_some(),
            "itertools.count 的基类是 object"
        );
        for name in [
            "repeat",
            "islice",
            "chain",
            "takewhile",
            "dropwhile",
            "filterfalse",
            "accumulate",
            "starmap",
            "cycle",
            "pairwise",
            "batched",
            "zip_longest",
            "compress",
            "combinations",
            "combinations_with_replacement",
            "permutations",
            "product",
        ] {
            let ty = self.alloc_type_raw(
                name,
                core::mem::size_of::<crate::builtin_objects::ItStateObject>(),
                crate::builtin_objects::ItStateObject::slots()
                    // **同上**（round 85）：`chain.__next__` 等属性面 ✓。
                    .with_getattr(crate::builtin_objects::iterator_getattr),
            );
            assert!(
                self.register_bases(ty, vec![object_type]).is_some(),
                "itertools 的迭代器类型基类是 object"
            );
        }
    }

    /// 引导第 7 段（同文件原顺序搬入；跨段引用经 `type_named` 重新取）。
    pub(crate) fn  bootstrap_iterator_registration(&self) {
        let iterator_types: Vec<NonNull<TypeObject>> = [
            "tuple_iterator",
            "list_iterator",
            "str_ascii_iterator",
            "dict_keyiterator",
            "set_iterator",
            "bytes_iterator",
            "bytearray_iterator",
        ]
        .iter()
        .map(|name| self.type_named(name).expect("迭代器类型已登记"))
        .collect();
        let object_type = self.hot_type(HotId::Object).expect("object 已登记");
        let none_type = self.hot_type(HotId::NoneType).expect("NoneType 已登记");
        let ellipsis_type = self.hot_type(HotId::Ellipsis).expect("ellipsis 已登记");
        let bool_type = self.hot_type(HotId::Bool).expect("bool 已登记");
        let int_type = self.hot_type(HotId::Int).expect("int 已登记");
        let float_type = self.hot_type(HotId::Float).expect("float 已登记");
        let str_type = self.hot_type(HotId::Str).expect("str 已登记");
        let slice_type = self.hot_type(HotId::Slice).expect("slice 已登记");
        let bytes_type = self.hot_type(HotId::Bytes).expect("bytes 已登记");
        let bytearray_type = self.hot_type(HotId::ByteArray).expect("bytearray 已登记");
        let memoryview_type = self.hot_type(HotId::MemoryView).expect("memoryview 已登记");
        let list_reverseiterator_type = self.hot_type(HotId::ListReverseIterator).expect("list_reverseiterator 已登记");
        let reversed_type = self.hot_type(HotId::Reversed).expect("reversed 已登记");
        let longrange_iterator_type = self.hot_type(HotId::LongRangeIterator).expect("longrange_iterator 已登记");
        let super_type = self.hot_type(HotId::Super).expect("super 已登记");
        let zip_type = self.hot_type(HotId::Zip).expect("zip 已登记");
        let range_iterator_type = self.hot_type(HotId::RangeIterator).expect("range_iterator 已登记");
        let tuple_type = self.hot_type(HotId::Tuple).expect("tuple 已登记");
        let list_type = self.hot_type(HotId::List).expect("list 已登记");
        let dict_type = self.hot_type(HotId::Dict).expect("dict 已登记");
        let range_type = self.hot_type(HotId::Range).expect("range 已登记");
        let frozenset_type = self.hot_type(HotId::FrozenSet).expect("frozenset 已登记");
        let set_type = self.hot_type(HotId::Set).expect("set 已登记");
        let function_type = self.hot_type(HotId::Function).expect("function 已登记");
        let builtin_function_type = self.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记");
        let method_type = self.hot_type(HotId::Method).expect("method 已登记");
        let generator_type = self.hot_type(HotId::Generator).expect("generator 已登记");
        let coroutine_type = self.hot_type(HotId::Coroutine).expect("coroutine 已登记");
        let async_generator_type = self.hot_type(HotId::AsyncGenerator).expect("async_generator 已登记");

        // **序列协议迭代器类型**（round 85，参照名 `iterator`）：载荷 `SequenceIteratorObject`，
        // 内部类型、不进 `TS-41` 表 —— `iter(<只有 __getitem__ 的对象>)` 的**惰性**迭代器 ✓。
        let sequence_iterator_type = self.alloc_type_raw(
            "iterator",
            core::mem::size_of::<crate::builtin_objects::SequenceIteratorObject>(),
            crate::builtin_objects::SequenceIteratorObject::slots(),
        );
        assert!(
            self.register_bases(sequence_iterator_type, vec![object_type]).is_some(),
            "OM-13：iterator 的基类也是 object"
        );

        // **`iter(callable, sentinel)` 的迭代器类型**（round 85，参照名 `callable_iterator`）：
        // 载荷是 `CallableIteratorObject`，内部类型、不进 `TS-41` 表（与 `frame` 同档 ✓）。
        let callable_iterator_type = self.alloc_type_raw(
            "callable_iterator",
            core::mem::size_of::<crate::builtin_objects::CallableIteratorObject>(),
            crate::builtin_objects::CallableIteratorObject::slots()
                // **属性面**（round 185）：`__next__`／`__iter__`／`__reduce__` ✓（pickle 用例 ✓）。
                .with_getattr(crate::builtin_objects::callable_iterator_getattr),
        );
        assert!(
            self.register_bases(callable_iterator_type, vec![object_type]).is_some(),
            "OM-13：callable_iterator 的基类也是 object"
        );

        // **内部** Frame 类型：执行器要给被调函数建帧（不进 `TS-41` 的内建表）
        let frame_type = self.alloc_type_raw(
            "frame",
            core::mem::size_of::<Frame>(),
            Frame::slots(),
        );
        assert!(
            self.register_bases(frame_type, vec![object_type]).is_some(),
            "OM-13：内部 Frame 类型的基类也是 object"
        );
        // **帧可挂实例字典**（round 179）：`f_trace`／`f_trace_lines`／`f_trace_opcodes` 是**可写**属性
        // （`sys._getframe(0).f_trace = True` ✓；`test_frame.test_lineno_with_tracing` ✓）——挂载的字典
        // 由 `Header.dict` 那条通道管，GC 的 `children_of` 已把 `instance_dict()` 算作边 ✓（OM-14）。
        // SAFETY: frame_type 是刚建好的类型对象，存活 ✓。
        unsafe { frame_type.as_ref() }.mark_external_instance_dict();

        // **内部** code 类型：`compile::instantiate` 与 `Instance::code_with_qualname` 都按
        // "引导期已登记"取它（两处的 `expect` 就是这么写的）⇒ 它必须与 `Frame` 一样在这里登记。
        // 少了这一格，那条 `expect` 只在测试自己登记过时才成立、生产路径会 panic。
        // 同样**不进** `TS-41` 的内建类型表。
        let code_type = self.alloc_type_raw(
            "CodeObject",
            core::mem::size_of::<crate::CodeObject>(),
            crate::CodeObject::slots(),
        );
        assert!(
            self.register_bases(code_type, vec![object_type]).is_some(),
            "OM-13：内部 code 类型的基类也是 object"
        );

        // **内部哨兵**：`CALL` 的 NULL 槽位。它**不**进 `TS-41` 的内建类型表，
        // 也不许暴露给 Python，故不走 `register_from_table`。
        let null_type = self.alloc_type_raw(
            "NULL",
            core::mem::size_of::<NullObject>(),
            Slots::new(NullObject::dealloc),
        );
        assert!(
            self.register_bases(null_type, vec![object_type]).is_some(),
            "OM-13：内部哨兵的基类也是 object"
        );

        // **内部** `_thread` 的两个锁类型（第 280 轮 ✓）：`lock` 与 `RLock` 共用同一份载荷
        // （`ThreadLockObject` ✓），差别只在**方法语义**（可重入靠**类型名**判 ✓）⇒ 都**不进**
        // `TS-41` 的内建类型表 ✓（与 `frame`／`CodeObject`／`NULL` 同款 ✓）。
        for lock_name in ["lock", "RLock"] {
            let lock_type = self.alloc_type_raw(
                lock_name,
                core::mem::size_of::<crate::builtin_objects::ThreadLockObject>(),
                crate::builtin_objects::ThreadLockObject::slots(),
            );
            assert!(
                self.register_bases(lock_type, vec![object_type]).is_some(),
                "OM-13：`_thread` 锁类型的基类也是 object"
            );
        }

        // 基类关系：`bool ⊂ int`（TS-40 点名），其余都是 `object` 的直接子类——全部查表
        for ty in iterator_types
            .iter()
            .copied()
            .chain([
                function_type,
                generator_type,
                coroutine_type,
                async_generator_type,
                builtin_function_type,
                method_type,
                none_type,
                int_type,
                bool_type,
                float_type,
                str_type,
                bytes_type,
                bytearray_type,
                list_reverseiterator_type,
                reversed_type,
                longrange_iterator_type,
                range_iterator_type,
                zip_type,
                super_type,
                slice_type,
                tuple_type,
                list_type,
                dict_type,
                set_type,
                frozenset_type,
                range_type,
                memoryview_type,
            ])
        {
            self.register_from_table(ty);
        }

        // **OM-23**：单例——`None`／`True`／`False`／小整数／**空串**
        let null = self.adopt(NullObject::new(null_type)).cast::<Header>();
        let none = self.adopt(NoneObject::new(none_type)).cast::<Header>();
        let ellipsis = self
            .adopt(NoneObject::new(ellipsis_type))
            .cast::<Header>();
        let true_ = self.adopt(BoolObject::new(bool_type, true)).cast::<Header>();
        let false_ = self.adopt(BoolObject::new(bool_type, false)).cast::<Header>();
        let empty_str = self
            .adopt(StrObject::new(str_type, String::new()))
            .cast::<Header>();
        // **OM-23**：空元组（与空串同类）——`() is ()` **必须**为真（`is` 可观测）
        let empty_tuple = self
            .adopt(TupleObject::new(tuple_type, Vec::new()))
            .cast::<Header>();

        let count = (SMALL_INT_MAX - SMALL_INT_MIN + 1) as usize;
        let mut small_ints = Vec::with_capacity(count);
        for value in SMALL_INT_MIN..=SMALL_INT_MAX {
            small_ints.push(self.adopt(IntObject::new(int_type, IntValue::Small(value))).cast::<Header>());
        }

        assert!(
            self.singletons
                .set(Singletons::new(
                    none_type,
                    bool_type,
                    int_type,
                    str_type,
                    null,
                    empty_str,
                    empty_tuple,
                    none,
                    ellipsis,
                    true_,
                    false_,
                    small_ints,
                ))
                .is_ok(),
            "单例表在 Instance::new 里只设一次"
        );
    }

}
