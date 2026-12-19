// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Instance {
    /// **OM-23**：按实例创建单例（`None`／`True`／`False`／小整数）。
    ///
    /// 引导期还不能借出 `&Instance` 造 `Owned` 守卫，所以走 [`Instance::adopt`]：
    /// 引用由实例自己持有，随实例销毁一起释放（`OM-2`）。
    /// 按 `TS-41` 的**探测表**登记一个类型的基类（MRO 由 C3 算）。
    ///
    /// 层次**不手写**：基类名字取自 `crate::builtin_types`。基类必须**先**注册（表里的顺序
    /// 是参照实现的顺序，但引导期按依赖手工排序）。
    pub(crate) fn register_from_table(&self, ty: NonNull<TypeObject>) {
        // SAFETY: ty 由本实例的注册表持有。
        let name = unsafe { ty.as_ref() }.name();
        let entry = crate::builtin_types::builtin_type(name)
            .unwrap_or_else(|| panic!("TS-41：{name} 必须在探测表里"));
        let bases: Vec<NonNull<TypeObject>> = entry
            .bases
            .iter()
            .map(|base| {
                self.type_named(base).unwrap_or_else(|| {
                    panic!("TS-41：{name} 的基类 {base} 必须先于它注册")
                })
            })
            .collect();
        assert!(
            self.register_bases(ty, bases).is_some(),
            "OM-13：{name} 的 MRO 应当可线性化"
        );
    }

    /// **TS-41**／**TS-42** 的第一阶梯＋**容器的 M2 起步**：`object`／`type`／`NoneType`／
    /// `bool`／`int`／`float`／`str`／`tuple`／`list`／`dict`／`set`。
    ///
    /// 层次**不手写**：基类关系取自 `crate::builtin_types` 的探测表（`TS-41`），MRO 由
    /// **C3**（`OM-13`）算出。**禁止**为了省事直接写一份 MRO。
    pub(crate) fn bootstrap_builtin_types(&self) {
        self.bootstrap_core_scalars();
        self.bootstrap_containers_iters();
        self.bootstrap_context_thread();
        self.bootstrap_function_family();
        self.bootstrap_errors_cells();
        self.bootstrap_frame_singletons();
        self.bootstrap_iterator_registration();
        self.bootstrap_type_natives();
        self.bootstrap_build_class();
    }

    /// 引导第 1 段（同文件原顺序搬入；跨段引用经 `type_named` 重新取）。
    pub(crate) fn  bootstrap_core_scalars(&self) {
        let object_type = self.alloc_type_raw(
            "object",
            core::mem::size_of::<PlainObject>(),
            Slots::new(PlainObject::dealloc).with_new(crate::builtin_objects::plain_new),
        );
        self.register_from_table(object_type);

        // **`object.__hash__`**（第 309 轮）：本层先前**没有**它 ✗ ⇒ `C.__hash__`／`ref.__hash__`
        // 这类"在**类型对象**上取 dunder"的属性访问当场报 `AttributeError: 'type' object has no
        // attribute '__hash__'` ✗（`Lib/weakref.py:89` 的 `__hash__ = ref.__hash__` 正栽在这 ✓，
        // 那一族 **31** 个模块 ✓）。这里按"**身份哈希**"接一个 ✓（同一对象在同一进程里恒定 ✓；
        // 与参照各类型的哈希值**不一致** ✗ —— 如实登记 ✓：本层的字典查键走 `values_equal` ✓，
        // 不靠这个值 ✓）。
        // 元类型（`type`）也是对象；表里 `type` 的基类就是 `object`
        let metatype = self.metatype.get().expect("元类型在 Instance::new 里已引导");
        self.register_from_table(metatype);

        let _none_type = self.alloc_type_raw(
            "NoneType",
            core::mem::size_of::<NoneObject>(),
            Slots::new(NoneObject::dealloc)
                .with_repr(crate::builtin_objects::none_repr)
                .with_str(crate::builtin_objects::none_repr),
        );

        // **`...` 的类型**（第 177 轮）：名字取自 `TS-41` 探测表 ✓（表里本来就有 `ellipsis` ✓）。
        // 载荷借 `NoneObject`（**空载荷** ✓）—— 只作单例载体 ✓，语义由类型名承担 ✓。
        let ellipsis_type = self.alloc_type_raw(
            "ellipsis",
            core::mem::size_of::<NoneObject>(),
            Slots::new(NoneObject::dealloc)
                // **`repr(...)` ⇒ `Ellipsis`** ✓（round 51；参照 ✓）。
                .with_repr(crate::builtin_objects::ellipsis_repr)
                .with_str(crate::builtin_objects::ellipsis_repr),
        );
        assert!(
            self.register_bases(ellipsis_type, vec![object_type]).is_some(),
            "ellipsis 的基类是 object"
        );
        let _bool_type = self.alloc_type_raw(
            "bool",
            core::mem::size_of::<BoolObject>(),
            Slots::new(BoolObject::dealloc)
                .with_new(crate::builtin_objects::bool_new)
                .with_repr(crate::builtin_objects::bool_repr)
                .with_str(crate::builtin_objects::bool_repr)
                // **`bool` 也走 `int` 的属性面** ✓（round 47）：`.real`／`.imag`／`to_bytes` …
                // 参照里都是 `int` 那一套描述符 ✓（`test_bool.test_real_and_imag` 钉住 ✓）。
                // 属性查找只看**实例自己的类型**的 getattr 槽（不走 MRO）⇒ 必须显式挂同一份 ✓。
                .with_getattr(crate::builtin::int::int_getattr),
        );
        // **`bool` 不可被继承** ✓（`AB-37` 的 `PA_TYPE_FINAL`；参照 `class C(bool)` ⇒
        // `TypeError: type 'bool' is not an acceptable base type` ✓，`test_bool.test_subclass` 钉住 ✓）。
        // SAFETY: 刚由本实例分配、存活。
        unsafe { _bool_type.as_ref() }.mark_final();
        let _int_type = self.alloc_type_raw(
            "int",
            core::mem::size_of::<IntObject>(),
            Slots::new(IntObject::dealloc)
                .with_new(crate::builtin::int::int_new)
                .with_repr(crate::builtin::int::int_repr)
                .with_str(crate::builtin::int::int_repr)
                // **方法面**（第 195 轮）：`to_bytes`／`bit_length` ✓。
                .with_getattr(crate::builtin::int::int_getattr),
        );
        let _float_type = self.alloc_type_raw(
            "float",
            core::mem::size_of::<FloatObject>(),
            Slots::new(FloatObject::dealloc)
                .with_new(crate::builtin::float::float_new)
                .with_repr(crate::builtin::float::float_repr)
                .with_str(crate::builtin::float::float_repr)
                // **方法面**（第 352 轮）：`is_integer`／`as_integer_ratio` ✓。
                .with_getattr(crate::builtin::float::float_getattr),
        );
        let _str_type = self.alloc_type_raw(
            "str",
            core::mem::size_of::<StrObject>(),
            Slots::new(StrObject::dealloc)
                .with_new(crate::builtin_objects::str_new)
                .with_repr(crate::builtin_objects::str_repr)
                .with_str(crate::builtin_objects::str_str)
                // **方法面**（第 143 轮）：`Lib/` 里每个文件都在用字符串方法 ✓
                .with_getattr(crate::builtin_objects::str_getattr),
        );
    }

    /// 引导第 2 段（同文件原顺序搬入；跨段引用经 `type_named` 重新取）。
    pub(crate) fn  bootstrap_containers_iters(&self) {
        let object_type = self.hot_type(HotId::Object).expect("object 已登记");

        // **`slice`**（`P1-12` 的"索引／切片"；`TS-42` 把它排 M3+，但切片是这一档的判据）
        // **`classmethod`**（第 158 轮）：给 `Lib/abc.py` 的 `class abstractclassmethod(classmethod)` 用 ✓。
        // **`staticmethod`**（第 161 轮）：与 `classmethod` 同模式 ✓（`Lib/abc.py` 要它 ✓）。

        // **`_weakref` 的 `ref` 类型**（第 173 轮）：名字避开规格表 ✓（第 161 轮那种撞名教训 ✓）。


        let weakref_type = self.alloc_type_raw(


            "weakref",


            core::mem::size_of::<crate::builtin_objects::WeakRefObject>(),


            crate::builtin_objects::WeakRefObject::slots()
                // **构造器放 core** ✓（`builtin_objects` 是私有模块 ✗，stdlib 不能自己分配 ✓；
                // 与 `slice`／`classmethod` 同款：类型自身的 `new` 槽 ✓）。
                .with_new(crate::builtin_objects::weakref_new),


        );


        assert!(


            self.register_bases(weakref_type, vec![object_type]).is_some(),


            "weakref 的基类是 object"


        );



        let staticmethod_type = self.alloc_type_raw(

            "staticmethod",

            core::mem::size_of::<crate::builtin_objects::StaticMethodObject>(),

            crate::builtin_objects::StaticMethodObject::slots()
                .with_getattr(crate::builtin_objects::staticmethod_getattr)

                .with_new(crate::builtin_objects::staticmethod_new),

        );

        assert!(

            self.register_bases(staticmethod_type, vec![object_type]).is_some(),

            "staticmethod 的基类是 object"

        );


        // **`property`**（第 161 轮）：同模式第三份 ✓（`Lib/abc.py` 要它 ✓）。



        let property_type = self.alloc_type_raw(



            "property",



            core::mem::size_of::<crate::builtin_objects::PropertyObject>(),



            crate::builtin_objects::PropertyObject::slots()



                .with_new(crate::builtin::property::property_new)
                // **方法面**（第 186 轮）：`fget`／`fset`／`fdel` 取值 ＋ `getter`／`setter`／`deleter` ✓。
                .with_getattr(crate::builtin::property::property_getattr),



        );



        assert!(



            self.register_bases(property_type, vec![object_type]).is_some(),



            "property 的基类是 object"



        );




        let _classmethod_type = self.alloc_type_raw(
            "classmethod",
            core::mem::size_of::<crate::builtin_objects::ClassMethodObject>(),
            crate::builtin_objects::ClassMethodObject::slots()
                .with_new(crate::builtin_objects::classmethod_new)
                // **`__func__`／`__wrapped__`** ✓（第 346 轮）：上限榜上 39 个模块
                // `AttributeError: 'classmethod' object has no attribute '__func__'` ✓。
                .with_getattr(crate::builtin_objects::classmethod_getattr),
        );

        let _slice_type = self.alloc_type_raw(
            "slice",
            core::mem::size_of::<SliceObject>(),
            crate::builtin_objects::SliceObject::slots()
                .with_new(crate::builtin_objects::slice_new)
                .with_repr(crate::builtin_objects::slice_repr)
                // **属性面**（第 151 轮）：`slice(1, 3).start` 等 ✓
                .with_getattr(crate::builtin_objects::slice_getattr),
        );

        // **`bytes`**（`P1-12`／`TS-42` 的"M2 之后、M3 之前"档：`marshal` 与 `co_code` 要它）
        let _bytes_type = self.alloc_type_raw(
            "bytes",
            core::mem::size_of::<BytesObject>(),
            crate::builtin_objects::BytesObject::slots()
                .with_new(crate::builtin_objects::bytes_new)
                .with_repr(crate::builtin_objects::bytes_repr)
                .with_str(crate::builtin_objects::bytes_str)
                .with_getattr(crate::builtin_objects::bytes_getattr),
        );

        // **`bytearray`** ✓（第 226 轮，**M3 的这件** ✓）：可调用 ✓、可迭代 ✓ —— 与 `bytes` **共用载荷与槽** ✓
        //（**类型对象**不同 ✓ ⇒ `type(iter(bytearray()))` 给 **`bytearray_iterator`** ✓，与 `bytes_iterator` **分开** ✓）。
        // **如实记** ✗：目前只做**空** `bytearray()` ✓（可变字节面随后接 ✓）。
        // **`bytearray` 有自己的载荷** ✓（第 642 轮 ✗ 修）：`BytearrayObject`（`RefCell<Vec<u8>>` ✓ 可变的
        // 字节串 ✓）—— 先前借 `BytesObject`（`Vec<u8>` 不可变 ✗）⇒ `re._compiler` 的
        // `data[0:0] = …`／`mapping[i] = …` 全部报"下标赋值只接线了 list／dict" ✗。
        let _bytearray_type = self.alloc_type_raw(
            "bytearray",
            core::mem::size_of::<crate::builtin_objects::BytearrayObject>(),
            crate::builtin_objects::BytearrayObject::slots()
                .with_new(crate::builtin_objects::bytearray_new)
                .with_repr(crate::builtin_objects::bytearray_repr)
                .with_str(crate::builtin_objects::bytearray_repr)
                .with_getattr(crate::builtin_objects::bytearray_getattr),
        );

        // **`memoryview` 最小面** ✓（task-22 ✓）：构造 ＋ `cast`／`tobytes`／`tolist`／`len`／索引读写 ✓
        // （方法面由 `memoryview_new` 惰性挂 ✓）—— **载荷不新增** ✗：视图就是 `AttributeObject`
        // ＋ 实例字典（`_source`／`_format`／`_itemsize`／`_offset`／`_nbytes` ✓），**共享底层** ✓。
        // 与 `bytearray` **同款**：在 `builtin_types.rs` 里只是 `Ladder::Later` 占位 ✓，这里带槽建出来 ✓。
        let memoryview_type = self.alloc_type_raw(
            "memoryview",
            core::mem::size_of::<crate::builtin_objects::AttributeObject>(),
            crate::builtin_objects::AttributeObject::slots()
                .with_new(crate::builtin_objects::memoryview_call_new)
                .with_getattr(crate::builtin_objects::memoryview_getattr),
        );
        let _ = memoryview_type;

        // **`_typing` 轮 1 的两个类型** ✓（task-24 ✓）：`TypeVar`（`new` 槽 ＋ 属性面 ✓）与
        // `NoDefaultType`（回单例 ✓）—— 与 `memoryview`／`bytearray` 同款：`builtin_types.rs` 里
        // 只是 `Ladder::Later` 占位 ✓，这里带槽建出来 ✓。
        crate::builtin::typing::build_typing_types(self);
    }

    /// 引导第 3 段（同文件原顺序搬入；跨段引用经 `type_named` 重新取）。
    pub(crate) fn  bootstrap_context_thread(&self) {

        // **`list_reverseiterator`** ✓（第 227 轮）：与其它内建迭代器同构 ✓（`IteratorObject` ＋ 那套槽 ✓）；
        // **方向由类型决定** ✓ ⇒ 不必给载荷加字段 ✓。
        let _list_reverseiterator_type = self.alloc_type_raw(
            "list_reverseiterator",
            core::mem::size_of::<IteratorObject>(),
            IteratorObject::slots()
                // **属性面**（round 111）：`__next__`／`__iter__`／`__reduce__`／`__setstate__` ✓
                //（pickle 的 `test_reversed_pickle` ✓）。
                .with_getattr(crate::builtin_objects::iterator_getattr),
        );

        // **`reversed`** ✓（第 727 轮）：`reversed(序列)` 的**通用惰性迭代器**（序列协议：
        // `__len__` ＋ `__getitem__` ✓）；`IteratorObject` 载荷 ＋ 类型区分方向 ✓。
        let _reversed_type = self.alloc_type_raw(
            "reversed",
            core::mem::size_of::<IteratorObject>(),
            IteratorObject::slots()
                .with_getattr(crate::builtin_objects::iterator_getattr),
        );

        // **`longrange_iterator`** ✓（第 228 轮）：`range()` 的**大整数上限**那一支；载荷与 `islice` 同构 ✓
        //（我们的 `range` 本来就是 `islice(count(…))` ✓），只是**类型不同** ✓ —— 参照也分成两个名字 ✓。
        let _longrange_iterator_type = self.alloc_type_raw(
            "longrange_iterator",
            core::mem::size_of::<crate::builtin_objects::ItStateObject>(),
            crate::builtin_objects::ItStateObject::slots()
                // **属性面**（round 185）：`__next__`／`__iter__`／`__reduce__` ✓（pickle 用例 ✓）。
                .with_getattr(crate::builtin_objects::range_iterator_getattr),
        );

        // **`super`** ✓（第 233 轮）：**零参**形式 ✓ —— 载荷用 `AttributeObject`（存 `__thisclass__`／`__self__` ✓），
        // 查表走 `attribute_lookup` 里的**专用分支** ✓（要在那里才能造出"绑定方法" ✓）。
        let _super_type = self.alloc_type_raw(
            "super",
            core::mem::size_of::<crate::builtin_objects::AttributeObject>(),
            crate::builtin_objects::AttributeObject::slots(),
        );

        // **`zip`** ✓（第 229 轮）：载荷与 `zip_longest` 同构 ✓ —— **取最短** ✓。
        // 表里**早有 `zip` 这个名字** ✓（`builtin_types.rs` ✓）⇒ 不必加表条目 ✓。
        let _zip_type = self.alloc_type_raw(
            "zip",
            core::mem::size_of::<crate::builtin_objects::ItStateObject>(),
            crate::builtin_objects::ItStateObject::slots(),
        );

        // **`map`**／**`filter`**（`P3-41` round 41）：**惰性迭代器类型** ✓（参照里它们就是迭代器 ✓）。
        // 载荷与 `zip` 同构（`ItStateObject`）——`map` 是"zip 取一行再套函数"、`filter` 是单 inner ＋ 谓词 ✓。
        let _map_type = self.alloc_type_raw(
            "map",
            core::mem::size_of::<crate::builtin_objects::ItStateObject>(),
            crate::builtin_objects::ItStateObject::slots(),
        );
        let _filter_type = self.alloc_type_raw(
            "filter",
            core::mem::size_of::<crate::builtin_objects::ItStateObject>(),
            crate::builtin_objects::ItStateObject::slots(),
        );

        // **`range_iterator`** ✓（第 228 轮）：`range()` 的**常规**那一支 ✓（参照的名字 ✓）。
        let _range_iterator_type = self.alloc_type_raw(
            "range_iterator",
            core::mem::size_of::<crate::builtin_objects::ItStateObject>(),
            crate::builtin_objects::ItStateObject::slots()
                // **属性面**（round 185）：`__next__`／`__iter__`／`__reduce__` ✓（`test_iter` 的
                // `check_pickle` 一族：`pickle.dumps(iter(range(10)))` ✓）。
                .with_getattr(crate::builtin_objects::range_iterator_getattr),
        );

        // **`FrameLocalsProxy`**（round 177）：`frame.f_locals` 对函数帧给出的**可写穿**视图
        // （PEP 667 的 3.13+ 口径 ✓；`test_frame.TestFrameLocals` 一族 ✓）。
        let _frame_locals_proxy_type = self.alloc_type_raw(
            "FrameLocalsProxy",
            core::mem::size_of::<crate::builtin_objects::FrameLocalsProxy>(),
            crate::builtin_objects::FrameLocalsProxy::slots(),
        );

        // 容器：`TS-42` 的 M2 起步（层次取自探测表）
        let _tuple_type = self.alloc_type_raw(
            "tuple",
            core::mem::size_of::<TupleObject>(),
            TupleObject::slots()
                .with_new(crate::builtin_objects::tuple_new)
                .with_repr(crate::builtin_objects::tuple_repr)
                // **方法面** ✓（task-26 ②）：`count`／`index`（实例路径绑 self ✓）。
                .with_getattr(crate::builtin_objects::tuple_getattr)
        );
        let _list_type = self.alloc_type_raw(
            "list",
            core::mem::size_of::<ListObject>(),
            ListObject::slots()
                .with_new(crate::builtin::list::list_new)
                .with_repr(crate::builtin::list::list_repr)
                // `traverse`／`clear` **不在这里挂** ✓ —— `ListObject::slots()`（`builtin_objects.rs`
                // 里那个 impl ✓）已经含了 ✓，**一处真相** ✓；且静态检查 `gc_field_coverage` 只读
                // 那个 impl 块 ✓（在这里重复挂一次会让真相分叉 ✗）。
                // **方法面**（第 143 轮）
                .with_getattr(crate::builtin::list::list_getattr),
        );
        let _dict_type = self.alloc_type_raw(
            "dict",
            core::mem::size_of::<DictObject>(),
            DictObject::slots()
                .with_new(crate::builtin_objects::dict_new)
                .with_repr(crate::builtin_objects::dict_repr)
                // **方法面**（第 145 轮）
                .with_getattr(crate::builtin_objects::dict_getattr),
        );
        // **`mappingproxy`**（round 112）：`types.MappingProxyType = type(type.__dict__)` ✓ ——
        // 载荷／方法面沿用 `dict`（MRO 里把 dict 作基类 ✓），`repr` 换成 `mappingproxy({...})` ✓。
        let _mappingproxy_type = self.alloc_type_raw(
            "mappingproxy",
            core::mem::size_of::<DictObject>(),
            DictObject::slots()
                .with_new(crate::instance::constructors::mappingproxy_new)
                .with_repr(crate::instance::constructors::mappingproxy_repr)
                // 自己的 `copy`（按来源类型）＋其余委托 dict ✓。
                .with_getattr(crate::instance::constructors::mappingproxy_getattr),
        );
        let _ = self.register_bases(
            self.hot_type(HotId::MappingProxy).expect("刚建"),
            vec![self.hot_type(HotId::Dict).expect("dict 已登记")],
        );
        // **`memoryview`** ✓（第 187 轮）：被 `_collections_abc.py:1062` 的 `Sequence.register(memoryview)` 用到 ✓
        // ⇒ 与 `range`／`frozenset` 同款：**名字必须是类型** ✓。
        // **如实说** ✗：本层**还没有**内存视图语义 ✓ ⇒ 载荷借 `BytesObject` ✓ 且**不挂构造槽** ✗
        //（照参照造出真正的 `memoryview` 随后补 ✓）。
        let mut memoryview_slots = crate::builtin_objects::BytesObject::slots();
        memoryview_slots.new = None;
        let _memoryview_type = self.alloc_type_raw(
            "memoryview",
            core::mem::size_of::<crate::builtin_objects::BytesObject>(),
            memoryview_slots,
        );

        // **`range`** ✓（第 237 轮）：参照里它是**类型** ✓（`Range.register(range)` 一族 ✓）⇒ 本层补上它的**类型对象** ✓
        //（构造槽 `range_new` 见 core ✓）。**如实说** ✗：`range(n)` 给出的仍是**迭代器** ✓ ⇒ `type(range(n))` 现在
        // 给 `range_iterator` ✗（参照给 `range` ✓）—— 既有偏差 ✓，本轮**不动**它 ✓（只让**名字**成为类型 ✓）。
        // **`range` 是真对象** ✓（第 627 轮 ✗ 修）：载荷 `RangeObject`（三整数 ＋ 大整数上限位 ✓），
        // 槽挂**构造** ✓／`repr` ✓／方法面（`__len__`／`__getitem__`／`__iter__` ✓）—— 先前 `range()`
        // 直接造 `islice(count(...))` 再改型成 `range_iterator` ✗ ⇒ `type(range(5))` 是迭代器 ✓、
        // `range(5)[1:3]` 报"切不了 range_iterator" ✗（`Lib/re` 就断在这 ✓）。
        let _range_type = self.alloc_type_raw(
            "range",
            core::mem::size_of::<crate::builtin_objects::RangeObject>(),
            crate::builtin_objects::RangeObject::slots()
                .with_new(crate::builtin_objects::range_new)
                .with_repr(crate::builtin_objects::range_repr)
                .with_getattr(crate::builtin_objects::range_getattr),
        );

        // **`complex`** ✓（task-30／P3-34）：真正的复数载荷（`ComplexObject{real, imag}` ✓）＋
        // 构造／表示／属性槽 ✓。第 640 轮的占位（借 `BytesObject`、无构造槽 ✗）已替换——
        // `task-29` 的 `LOAD_CONST` 实例化与 `task-31` 的 stdlib 构造器都按真类型走 ✓。
        let complex_type = self.alloc_type_raw(
            "complex",
            core::mem::size_of::<crate::builtin_objects::ComplexObject>(),
            crate::builtin_objects::ComplexObject::slots(),
        );
        // **层次要登记** ✓（`OM-13`／`TS-41`：MRO 由 C3 算，禁止手写 ✓）：先前占位类型漏了这一步 ✗
        // ⇒ `complex.__mro__` 为空、`issubclass(complex, object)` 假、类型字典里的方法也查不到 ✗。
        assert!(
            self.register_bases(
                complex_type,
                vec![self.hot_type(HotId::Object).expect("object 已登记")],
            )
            .is_some(),
            "OM-13：`complex` 的基类是 `object`"
        );

        // **`frozenset`** ✓（第 236 轮）：与 `set` **同载荷同槽** ✓（`set_new` 收 **class** ⇒ 直接复用 ✓），
        // 只是**另一个类型对象** ✓（`abc.py:180` 要 `frozenset(abstracts)` ✓、
        // `_collections_abc.py:687` 要 `Set.register(frozenset)` ✓）。
        // **如实说** ✗：本层没有"不可变"这层语义 ✓（`frozenset` 的实例目前**仍可改** ✓，随后补 ✓）。
        let _frozenset_type = self.alloc_type_raw(
            "frozenset",
            core::mem::size_of::<SetObject>(),
            SetObject::slots()
                .with_new(crate::builtin::set::set_new)
                .with_repr(crate::builtin::set::set_repr)
                .with_getattr(crate::builtin::set::set_getattr),
        );

        let _set_type = self.alloc_type_raw(
            "set",
            core::mem::size_of::<SetObject>(),
            SetObject::slots()
                .with_new(crate::builtin::set::set_new)
                .with_repr(crate::builtin::set::set_repr)
                // **方法面**（第 146 轮）
                .with_getattr(crate::builtin::set::set_getattr),
        );

        // **`deque`**（第 331 轮）：`collections.deque` —— 上限榜上
        // `ImportError: cannot import name 'deque' from 'collections'` × 18 个模块的卡点 ✓。
        // 方法面在 `builtin::deque::deque_getattr` ✓；`__repr__`／`traverse`／`clear` 一并给 ✓。
        // **如实登记的未接面** ✗：迭代协议（`for x in deque(...)`）、下标、`__contains__`／`__eq__`、
        // `reverse` —— 随后补 ✓。
        let deque_type = self.alloc_type_raw(
            "deque",
            core::mem::size_of::<crate::builtin_objects::DequeObject>(),
            crate::builtin_objects::DequeObject::slots()
                .with_new(crate::builtin::deque::deque_new)
                .with_getattr(crate::builtin::deque::deque_getattr),
        );
        // **基类只有 `object`** ✓：`deque` 不在探测表（`TS-41` 那份表是"参照里的事实" ✓）
        // ⇒ 不能走 `register_from_table` ✗（它会 panic ✓），直接按 C3 登记一条边 ✓（MRO 仍由核心算 ✓）。
        let deque_base = self.hot_type(HotId::Object).expect("object 已登记");
        assert!(
            self.register_bases(deque_type, vec![deque_base]).is_some(),
            "OM-13：deque 的 MRO 应当可线性化"
        );

    }

    /// 引导第 4 段（同文件原顺序搬入；跨段引用经 `type_named` 重新取）。
    pub(crate) fn  bootstrap_function_family(&self) {

        // **`_contextvars` 的三个类型**（第 332 轮）：`ContextVar`／`Token`／`Context` ——
        // `Lib/contextvars.py` 只做 `from _contextvars import Context, ContextVar, Token, copy_context`
        // ＋ `_collections_abc.Mapping.register(Context)` ✓ ⇒ `Context` 必须是**类型对象** ✓；
        // 上限榜上 `No module named '_contextvars'` 那一族（**49** 个模块）的卡点 ✓。
        // **如实登记的偏差** ✗：本层没有真正的上下文隔离（值存在变量自己身上 ✓），
        // `Context` 不承载独立状态 ✓ —— 单上下文的 `get`／`set`／`reset` 与参照一致 ✓。
        let context_var_type = self.alloc_type_raw(
            "ContextVar",
            core::mem::size_of::<crate::builtin_objects::ContextVarObject>(),
            crate::builtin_objects::ContextVarObject::slots()
                .with_new(crate::builtin::context::context_var_new)
                .with_getattr(crate::builtin::context::context_var_getattr),
        );
        let token_type = self.alloc_type_raw(
            "Token",
            core::mem::size_of::<crate::builtin_objects::TokenObject>(),
            crate::builtin_objects::TokenObject::slots()
                .with_getattr(crate::builtin_objects::token_getattr),
        );
        let context_type = self.alloc_type_raw(
            "Context",
            core::mem::size_of::<crate::builtin_objects::ContextObject>(),
            crate::builtin_objects::ContextObject::slots()
                .with_new(crate::builtin::context::context_new)
                .with_getattr(crate::builtin::context::context_getattr),
        );
        for (extra, label) in [
            (context_var_type, "ContextVar"),
            (token_type, "Token"),
            (context_type, "Context"),
        ] {
            let base = self.hot_type(HotId::Object).expect("object 已登记");
            assert!(
                self.register_bases(extra, vec![base]).is_some(),
                "OM-13：{label} 的 MRO 应当可线性化"
            );
        }

        // **`_thread._ThreadHandle`**（第 333 轮）：`Lib/threading.py` 在**模块级**就取这个名字 ✓
        // ⇒ 必须是个类型对象 ✓（本层没有真线程，句柄是个**类型占位** ✓，如实登记 ✓）。
        let thread_handle_type = self.alloc_type_raw(
            // 名字照参照 ✓（实测 `_thread._ThreadHandle.__name__ == '_ThreadHandle'` ✓）
            "_ThreadHandle",
            core::mem::size_of::<crate::builtin_objects::ThreadHandleObject>(),
            // **`_ThreadHandle()` 要能造** ✓（第 724 轮）：`Lib/threading.py` 的
            // `Thread.__init__` 里就有 `self._handle = _ThreadHandle()` ✓，而模块级 `_MainThread()`
            // 一跑就踩它 ✗（实测 `TypeError: cannot create '_ThreadHandle' instances` ✓）
            // ⇒ 补 `tp_new`（`plain_new` 按登记尺寸分配 ✓，与 `object`／`bool` 同一手法 ✓）。
            crate::builtin_objects::ThreadHandleObject::slots()
                .with_new(crate::builtin::thread::thread_handle_slot_new)
                .with_getattr(crate::builtin::thread::thread_handle_getattr),
        );
        {
            let base = self.hot_type(HotId::Object).expect("object 已登记");
            assert!(
                self.register_bases(thread_handle_type, vec![base]).is_some(),
                "OM-13：ThreadHandle 的 MRO 应当可线性化"
            );
        }
    }

    /// 引导第 5 段（同文件原顺序搬入；跨段引用经 `type_named` 重新取）。
    pub(crate) fn  bootstrap_errors_cells(&self) {
        let object_type = self.hot_type(HotId::Object).expect("object 已登记");

        // `function`：`TS-42` 的 M2（调用与返回族逼出来的）
        let function_type = self.alloc_type_raw(
            "function",
            core::mem::size_of::<FunctionObject>(),
            FunctionObject::slots()
                .with_repr(crate::builtin::function::function_repr)
                .with_getattr(crate::builtin::function::function_getattr),
        );
        // **函数也有 `__dict__`** ✓（第 194 轮：CPython 里函数可挂任意属性 ✓ —— importlib 一带真的会设 ✓，
        // 第 193 轮那条 `'function' object has no attribute '__name__' and no __dict__ ...` 就是它缺 ✓）。
        // 用**外部字典**那一档 ✓：载荷保持 `FunctionObject` 不变 ✓（`mark_has_instance_dict` **不能用** ✗ ——
        // 它要求载荷本身就是 `AttributeObject` ✓），随后既有的**惰性挂载**路径自会生效 ✓。
        // SAFETY: function_type 是刚建好的类型对象，存活 ✓。
        unsafe { function_type.as_ref() }.mark_external_instance_dict();


        // 迭代器类型：名字**照探测表**取（`str` 的迭代器在这台机器上叫 `str_ascii_iterator`）
        // 后两个的**可迭代对象**（`bytes`／`bytearray`）本身排在 M3+，故它们现在只是类型存在
        // （`TS-42` 的 M2 要求"迭代器对象"齐备），不会被 `GET_ITER` 选中。
        let _iterator_types: Vec<NonNull<TypeObject>> = [
            "tuple_iterator",
            "list_iterator",
            "str_ascii_iterator",
            "dict_keyiterator",
            "set_iterator",
            "bytes_iterator",
            "bytearray_iterator",
        ]
        .iter()
        .map(|name| {
            self.alloc_type_raw(
                name,
                core::mem::size_of::<IteratorObject>(),
                IteratorObject::slots()
                    // **属性面**（round 111）：pickle 的 `__reduce__`／`__setstate__`、
                    // `it.__next__`／`it.__iter__` ✓（`test_iterator_pickle` ✓）。
                    .with_getattr(crate::builtin_objects::iterator_getattr),
            )
        })
        .collect();

        // 原生可调用对象（`AB-24` 的宿主函数、`__build_class__` 一类内建函数的落点）
        let _builtin_function_type = self.alloc_type_raw(
            "builtin_function_or_method",
            core::mem::size_of::<BuiltinFunctionObject>(),
            BuiltinFunctionObject::slots()
                // **名字类属性**（第 406 轮 ✓）：`fractions.py` 导入期读 `operator.add.__name__` ✓
                .with_getattr(crate::builtin_objects::builtin_function_getattr),
        );

        // 绑定方法（`OM-11` 的 `getattr` 查到函数时的产物）
        let _method_type = self.alloc_type_raw(
            "method",
            core::mem::size_of::<MethodObject>(),
            MethodObject::slots()
                .with_repr(crate::builtin_objects::method_repr)
                .with_getattr(crate::builtin_objects::method_getattr)
                // **`types.MethodType(fn, obj)` 的构造**（round 109）：`Lib/contextlib.py` 的
                // `MethodType(cm_exit, cm)`（`ExitStack.push` 一族 ✓）与 `unittest.mock` 的清理 ✓
                // —— 没有 new 槽 ⇒ `TypeError: cannot create 'method' instances` ✗。
                .with_new(crate::builtin::object::method_type_new),
        );

        // 生成器（`§10` 的生成器与协程族）：名字与基类照探测表
        let _generator_type = self.alloc_type_raw(
            "generator",
            core::mem::size_of::<GeneratorObject>(),
            GeneratorObject::slots()
                .with_repr(crate::builtin::generator::generator_repr)
                .with_getattr(crate::builtin::generator::generator_getattr),
        );

        // 协程（`§10` 的生成器与协程族）：载荷与生成器同形（一个挂起的帧 ＋ 标志），
        // 名字与基类照探测表；`repr` 的词是 `coroutine`（实测 `<coroutine object f at 0x…>`）。
        let _coroutine_type = self.alloc_type_raw(
            "coroutine",
            core::mem::size_of::<GeneratorObject>(),
            GeneratorObject::slots()
                .with_repr(crate::builtin_objects::coroutine_repr)
                .with_getattr(crate::builtin::generator::generator_getattr),
        );

        // 异步生成器（`CO_ASYNC_GENERATOR`，实测 `0x200`）：载荷同样与生成器同形，
        // 类型名与基类照探测表（实测 `async_generator` → `object`）。
        let _async_generator_type = self.alloc_type_raw(
            "async_generator",
            core::mem::size_of::<GeneratorObject>(),
            GeneratorObject::slots()
                .with_repr(crate::builtin_objects::async_generator_repr)
                .with_getattr(crate::builtin::generator::generator_getattr),
        );

        // `async_generator.__anext__()` 交出的 awaitable（参照实现的 `async_generator_asend`）。
        // 它是本层的**内部类型**（探测表里没有），故不走 `register_from_table`。
        let asend_type = self.alloc_type_raw(
            "async_generator_asend",
            core::mem::size_of::<AsendObject>(),
            AsendObject::slots(),
        );
        assert!(
            self.register_bases(asend_type, vec![object_type]).is_some(),
            "OM-13：asend 的基类也是 object"
        );

        // 异常层次（`TS-42` 的 M2）：**名字与基类都来自探测表**，按"基类先注册"的顺序反复扫。
        // 一个 `ExceptionObject` 载荷撑起整棵树（`TS-43`：布局自选）。
        let exception_names: Vec<&'static str> = crate::builtin_types::BUILTIN_TYPES
            .iter()
            .filter(|entry| entry.name == "BaseException" || entry.mro.contains(&"BaseException"))
            .map(|entry| entry.name)
            .collect();
        let exception_types: Vec<(NonNull<TypeObject>, &'static str)> = exception_names
            .iter()
            .map(|name| {
                (
                    self.alloc_type_raw(
                        name,
                        core::mem::size_of::<ExceptionObject>(),
                        ExceptionObject::slots()
                            .with_new(crate::builtin_objects::exception_new)
                            .with_repr(crate::builtin_objects::exception_repr)
                            .with_str(crate::builtin_objects::exception_str),
                    ),
                    *name,
                )
            })
            .collect();

        // **异常对象要有实例字典** ✓（第 213 轮）：`__traceback__`（以及以后的 `__notes__` ✓）就挂在它上面 ✓
        // —— 这是 `BC-60` 的**最小起步** ✓（`DIV-6` 的完整面仍留着 ✓）。
        for (ty, _) in &exception_types {
            // SAFETY: ty 由注册表持有。
            unsafe { ty.as_ref() }.mark_external_instance_dict();
        }
        let mut registered: Vec<&'static str> = vec!["object"];
        loop {
            let mut progressed = false;
            for (ty, name) in exception_types.iter() {
                if registered.contains(name) {
                    continue;
                }
                let entry = crate::builtin_types::builtin_type(name)
                    .unwrap_or_else(|| panic!("TS-41：{name} 必须在探测表里"));
                if entry.bases.iter().all(|base| registered.contains(base)) {
                    self.register_from_table(*ty);
                    registered.push(name);
                    progressed = true;
                }
            }
            if exception_types
                .iter()
                .all(|(_, name)| registered.contains(name))
            {
                break;
            }
            assert!(progressed, "TS-41：异常层次里有环或基类缺失");
        }
    }

}
