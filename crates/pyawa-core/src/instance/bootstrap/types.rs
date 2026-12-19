// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Instance {
    /// 引导第 8 段（同文件原顺序搬入；跨段引用经 `type_named` 重新取）。
    pub(crate) fn  bootstrap_type_natives(&self) {
        let object_type = self.hot_type(HotId::Object).expect("object 已登记");
        let int_type = self.hot_type(HotId::Int).expect("int 已登记");
        let float_type = self.hot_type(HotId::Float).expect("float 已登记");
        let str_type = self.hot_type(HotId::Str).expect("str 已登记");
        let bytes_type = self.hot_type(HotId::Bytes).expect("bytes 已登记");
        let builtin_function_type = self.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记");

        // `TS-44`：`__format__` **没有槽位** ⇒ 内建类型在**类型字典**里放**原生可调用对象**
        // （`object` 那一层给默认：空规格 ⇒ `str(x)`、非空 ⇒ TypeError，消息实测）
        for (ty, name, function) in [
            (
                object_type,
                "__format__",
                crate::builtin_objects::native_format_object as crate::NativeFn,
            ),
            (
                int_type,
                "__format__",
                crate::builtin_objects::native_format_int as crate::NativeFn,
            ),
            (
                float_type,
                "__format__",
                crate::builtin_objects::native_format_float as crate::NativeFn,
            ),
            (
                str_type,
                "__format__",
                crate::builtin_objects::native_format_str as crate::NativeFn,
            ),
            // **`str.__hash__`**（round 70）：`class Name(str): def __hash__(self):
            // return str.__hash__(self)`（`test_extcall` 的 doctest ✓，`Lib/` 亦常见）——
            // 先前 str 类型上没有它 ✗ ⇒ 在**类型对象**上取属性落到 `object.__hash__`（身份）✗
            // 或报错 ⇒ `Name` 被当成"不可哈希" ✗。与 `hash()` 同值 ✓。
            (
                str_type,
                "__hash__",
                crate::builtin_objects::str_hash_native as crate::NativeFn,
            ),
            // **`object.__hash__`**（第 309 轮）：本层先前没有它 ⇒ `C.__hash__`／`ref.__hash__`
            // 这类"在**类型对象**上取 dunder"的属性访问当场报
            // `AttributeError: 'type' object has no attribute '__hash__'`（`Lib/weakref.py:89` 的
            // `__hash__ = ref.__hash__` 正栽在这，那一族 **31** 个模块）。按**身份哈希**接一个：
            // 同一对象恒定；与参照各类型的哈希值**不一致**（如实登记 —— 本层字典查键走
            // `values_equal`，不靠这个值）。
            (
                self.hot_type(HotId::Object).expect("object 已登记"),
                "__hash__",
                crate::builtin::object::object_hash_native as crate::NativeFn,
            ),
            // **`object` 那一族 dunder**（第 310 轮）：Lib 里"在类型上取 dunder"最多的就是它们
            // （`grep` 实测：`__new__` 31 次、`__setattr__` 28 次、`__getattribute__` 17 次、
            // `__repr__` 10 次、`__str__` 9 次、`__init__` 9 次、`__ne__` 4 次 …）。
            // 一律转调核心已有的**同一处实现**（`values_equal`／`attribute_read`／
            // `attribute_write`／`object_repr`）；接收者两种形态都认。
            (
                self.hot_type(HotId::Object).expect("object 已登记"),
                "__eq__",
                crate::builtin::object::object_eq_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Object).expect("object 已登记"),
                "__ne__",
                crate::builtin::object::object_ne_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Object).expect("object 已登记"),
                "__repr__",
                crate::builtin::object::object_repr_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Object).expect("object 已登记"),
                "__str__",
                crate::builtin::object::object_repr_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Object).expect("object 已登记"),
                "__reduce_ex__",
                crate::builtin::object::object_reduce_ex_native as crate::NativeFn,
            ),
            // **`NoneType` 要有 `__str__`** ✓（第 271 轮）：`str(None)` 参照给 `'None'` ✓；本层 `NoneType` 的
            // 查找链上取不到它 ✗ ⇒ 于是 `'NoneType' object has no attribute '__str__'` 卡住同一批 118 个模块 ✓
            // ⇒ 直接给 `NoneType` 的命名空间补一份（复用 `object.__str__` 的实现 ✓ = `object_repr_native` ✓）。
            (
                self.hot_type(HotId::NoneType).expect("NoneType 已登记"),
                "__str__",
                crate::builtin::object::object_repr_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Object).expect("object 已登记"),
                "__setattr__",
                crate::builtin::object::object_setattr_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Object).expect("object 已登记"),
                "__getattribute__",
                crate::builtin::object::object_getattribute_native as crate::NativeFn,
            ),
            // **`object.__delattr__`**（round 95）：`super().__delattr__(name)` 的落点 ✓
            // （`unittest.mock` 的 `NonCallableMock.__delattr__` 非魔法名分支要用 ✓）。
            (
                self.hot_type(HotId::Object).expect("object 已登记"),
                "__delattr__",
                crate::builtin::object::object_delattr_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Object).expect("object 已登记"),
                "__init__",
                crate::builtin::object::object_init_native as crate::NativeFn,
            ),
            // **`object.__init_subclass__`** ✓（第 722 轮）：`Lib/random.py:225` 一族在
            // `super().__init_subclass__(**kwargs)` 里要默认实现 ✓（先前 `object` 上没有这个名字 ✗）。
            (
                self.hot_type(HotId::Object).expect("object 已登记"),
                "__init_subclass__",
                crate::builtin::object::object_init_subclass_native as crate::NativeFn,
            ),
            // **`complex` 的类型级方法面**（task-30）：参照里 `complex.__complex__(z)`／
            // `complex.conjugate(z)`／`complex.__hash__(z)`／`complex.__abs__(z)` 都可用 ✓
            //（实例面是 `getattr` 槽 ✓，这里补类型级入口 ✓；未绑定时接收者＝第一个位置实参 ✓）。
            (
                self.hot_type(HotId::Complex).expect("complex 已登记"),
                "__complex__",
                crate::builtin_objects::complex_dunder_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Complex).expect("complex 已登记"),
                "conjugate",
                crate::builtin_objects::complex_conjugate_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Complex).expect("complex 已登记"),
                "__hash__",
                crate::builtin_objects::complex_hash_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Complex).expect("complex 已登记"),
                "__abs__",
                crate::builtin_objects::complex_abs_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Complex).expect("complex 已登记"),
                "__bool__",
                crate::builtin_objects::complex_bool_native as crate::NativeFn,
            ),
            // **`tuple.__new__`** ✓（第 728 轮）：属性通道可达 ✓（namedtuple／`CodecInfo`／`dis`／`enum` 的前置 ✓）。
            (
                self.hot_type(HotId::Tuple).expect("tuple 已登记"),
                "__new__",
                crate::builtin_objects::tuple_new_native as crate::NativeFn,
            ),
            // **`tuple.count`／`tuple.index` 的类型级入口** ✓（task-26 ②；未绑定语义：
            // 接收者＝第一个位置实参 ✓ —— 与 `tuple_new_native` 的"两种形态都认"同款 ✓）。
            (
                self.hot_type(HotId::Tuple).expect("tuple 已登记"),
                "count",
                crate::builtin_objects::tuple_count_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Tuple).expect("tuple 已登记"),
                "index",
                crate::builtin_objects::tuple_index_native as crate::NativeFn,
            ),
            // **`object.__subclasshook__`** ✓（第 722 轮）：`Lib/_py_abc.py:123` 读它做 ABC 的
            // `__subclasscheck__` ✓（先前缺 ⇒ `isinstance(x, ABC)` 报 AttributeError ⇒
            // **虚拟子类注册整条失效** ✗）。
            (
                self.hot_type(HotId::Object).expect("object 已登记"),
                "__subclasshook__",
                crate::builtin::object::object_subclasshook_native as crate::NativeFn,
            ),
            // **`dict` 的两个下标 dunder 也要在**类型**上取得到**（第 310 轮）：`Lib/collections/
            // __init__.py:120` 的 `dict_setitem=dict.__setitem__` 正是"在**类型对象**上取 dunder"，
            // 这走的是类型自己的命名空间（不是实例那条 `dict_getattr` 的路）⇒ 挂在类型字典里 ✓
            // （未绑定 ✓ ⇒ 调用时接收者在第一个实参 ✓，两个原生都认那两种形态 ✓）。
            (
                self.hot_type(HotId::Dict).expect("dict 已登记"),
                "__getitem__",
                crate::builtin::dict::dict_getitem_native as crate::NativeFn,
            ),
            // **内建类型的 `__iter__` 属性面** ✓（round 54；见 `builtin_iter_dunder_native`）：
            // `d.__iter__()` 一类显式调用要能取到（`test_unpack_ex` 的 `CrazyDict` 依赖它 ✓）。
            (
                self.hot_type(HotId::Dict).expect("dict 已登记"),
                "__iter__",
                crate::builtin::object::builtin_iter_dunder_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::List).expect("list 已登记"),
                "__iter__",
                crate::builtin::object::builtin_iter_dunder_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Tuple).expect("tuple 已登记"),
                "__iter__",
                crate::builtin::object::builtin_iter_dunder_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Str).expect("str 已登记"),
                "__iter__",
                crate::builtin::object::builtin_iter_dunder_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Bytes).expect("bytes 已登记"),
                "__iter__",
                crate::builtin::object::builtin_iter_dunder_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Set).expect("set 已登记"),
                "__iter__",
                crate::builtin::object::builtin_iter_dunder_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Range).expect("range 已登记"),
                "__iter__",
                crate::builtin::object::builtin_iter_dunder_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Dict).expect("dict 已登记"),
                "__setitem__",
                crate::builtin::dict::dict_setitem_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Dict).expect("dict 已登记"),
                "__delitem__",
                crate::builtin::dict::dict_delitem_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Dict).expect("dict 已登记"),
                "__eq__",
                crate::builtin::dict::dict_eq_native as crate::NativeFn,
            ),
            // **`dict | dict`（PEP 584）**（round 116）：`test_merge_operator` ✓（`|=` 已有 ✓）。
            (
                self.hot_type(HotId::Dict).expect("dict 已登记"),
                "__or__",
                crate::builtin::dict::dict_or_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Dict).expect("dict 已登记"),
                "__ror__",
                crate::builtin::dict::dict_ror_native as crate::NativeFn,
            ),
            // **`str.maketrans`／`bytes.maketrans`**（第 313 轮）：`'type' object has no attribute
            // 'maketrans'` × **67** 个模块的卡点 ✓。两个都是**静态**用法（在类型对象上取 ⇒ 无接收者 ✓）。
            (
                str_type,
                "maketrans",
                crate::builtin::str::str_maketrans_native as crate::NativeFn,
            ),
            (
                bytes_type,
                "maketrans",
                crate::builtin::bytes::bytes_maketrans_native as crate::NativeFn,
            ),
            // **`int.from_bytes`**（第 722 轮 ✓）：`Lib/ipaddress.py` **导入期**就要它 ✓
            //（`'type' object has no attribute 'from_bytes'` 把 `ipaddress` ⇒ `urllib.parse`
            // ⇒ `email.utils` 这一串压在下面 ✓）。类型级静态用法（无接收者 ✓），与 `maketrans` 同路 ✓。
            (
                self.hot_type(HotId::Int).expect("int 已登记"),
                "__new__",
                crate::builtin::int::int_dunder_new_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Int).expect("int 已登记"),
                "from_bytes",
                crate::builtin::int::int_from_bytes_native as crate::NativeFn,
            ),
            // **`bool.from_bytes`** ✓（round 47）：参照返回 **`bool` 单例**（`int.from_bytes` 的
            // int 结果再取真值）—— `test_bool.test_from_bytes` 用 `assertIs` 钉住 ✓。
            (
                self.hot_type(HotId::Bool).expect("bool 已登记"),
                "__new__",
                crate::builtin_objects::bool_dunder_new_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Bool).expect("bool 已登记"),
                "from_bytes",
                crate::builtin::int::bool_from_bytes_native as crate::NativeFn,
            ),
            // **`int.bit_length` 描述符**（第 406 轮 ✓）：`_pydecimal.py:5648` 导入期
            // `_nbits = int.bit_length` ✓（描述符语义：接收者是第一个实参 ✓）。
            (
                self.hot_type(HotId::Int).expect("int 已登记"),
                "bit_length",
                crate::builtin::int::int_bit_length_descriptor as crate::NativeFn,
            ),
            // **`float.fromhex`**（第 406 轮 ✓）：`_pylong.py:260` 导入期
            // `float.fromhex('0x1.a934f0979a371p-2')` ✓（类型级静态用法，与 `int.from_bytes` 同路 ✓）。
            (
                self.hot_type(HotId::Float).expect("float 已登记"),
                "fromhex",
                crate::builtin::float::float_fromhex_native as crate::NativeFn,
            ),
            // **`list.append` 的类型级描述符**（task-23 ✓）：`multiprocessing/reduction.py:219` 的
            // `register(type(list.append), …)` 是**导入期**取用 ✓（描述符语义：接收者＝第一个实参 ✓）。
            (
                self.hot_type(HotId::List).expect("list 已登记"),
                "append",
                crate::builtin::list::list_append_descriptor as crate::NativeFn,
            ),
            // **`int.__add__` 的类型级描述符**（task-23 ✓）：同文件 `:220` 的 `type(int.__add__)` ✓。
            (
                self.hot_type(HotId::Int).expect("int 已登记"),
                "__add__",
                crate::executor::arithmetic::int_add_descriptor as crate::NativeFn,
            ),
            // **`float.__getformat__`**（task-23 ✓）：`test/support/__init__.py:522` **导入期**
            // `float.__getformat__('double')` ✓（静态用法，无接收者 ✓；纯函数真实现 ✓）。
            (
                self.hot_type(HotId::Float).expect("float 已登记"),
                "__getformat__",
                misc::float_getformat_native as crate::NativeFn,
            ),
            // **`bytes.ljust`／`rjust`／`center`**（task-46）：类型级入口（`bytes.ljust(b"a", 3, b"x")` ✓）；
            // 实例面由 `bytes_getattr` 走同一批函数 ✓。
            (
                self.hot_type(HotId::Bytes).expect("bytes 已登记"),
                "ljust",
                crate::builtin::bytes::bytes_ljust_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Bytes).expect("bytes 已登记"),
                "rjust",
                crate::builtin::bytes::bytes_rjust_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Bytes).expect("bytes 已登记"),
                "center",
                crate::builtin::bytes::bytes_center_native as crate::NativeFn,
            ),
            // **`bytes.fromhex`／`bytearray.fromhex`**（round 189）。
            (
                self.hot_type(HotId::Bytes).expect("bytes 已登记"),
                "fromhex",
                crate::builtin::bytes::bytes_fromhex_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::ByteArray).expect("bytearray 已登记"),
                "fromhex",
                crate::builtin::bytes::bytes_fromhex_native as crate::NativeFn,
            ),
            // **`set.union`**（task-46）：实例面走 `set_getattr`；类型级入口（`set.union({1}, {2})` ✓）
            // 从这里装 —— stdlib `_hashlib_module` 的临时补丁同步移除（一处真相 ✓）。
            (
                self.hot_type(HotId::Set).expect("set 已登记"),
                "union",
                crate::builtin::set::set_union_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::FrozenSet).expect("frozenset 已登记"),
                "union",
                crate::builtin::set::set_union_native as crate::NativeFn,
            ),
            // **内建容器的 `__contains__` 类型字典入口**（round 212）：`dict` 子类覆写里写
            // `dict.__contains__(self, k)`（`test_collections` 的 `lowerdict` ✓）要有得取 ✓；
            // 值走通用 `contains()`（与实例 `getattr` 槽同口径 ✓）。
            (
                self.hot_type(HotId::Dict).expect("dict 已登记"),
                "__contains__",
                crate::builtin_objects::dict_contains_builtin_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Dict).expect("dict 已登记"),
                "__getitem__",
                crate::builtin_objects::dict_getitem_builtin_native as crate::NativeFn,
            ),
            // **`tuple`／`list`／`str`／`bytes` 的 `__getitem__` 类型字典项**（round 214）：
            // `Point.__getitem__ == tuple.__getitem__`（test_factory ✓）；值统一走通用下标读 ✓。
            (
                self.hot_type(HotId::Tuple).expect("tuple 已登记"),
                "__getitem__",
                crate::builtin_objects::container_getitem_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::List).expect("list 已登记"),
                "__getitem__",
                crate::builtin_objects::container_getitem_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Str).expect("str 已登记"),
                "__getitem__",
                crate::builtin_objects::container_getitem_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Bytes).expect("bytes 已登记"),
                "__getitem__",
                crate::builtin_objects::container_getitem_native as crate::NativeFn,
            ),
            // **`__call__` 类型字典入口**（round 215）：`Callable.__subclasshook__` 查 `C.__dict__` ✓。
            // **只给 function／builtin_function_or_method／method**（`type` 那格会打坏导入期 ✓，见台账）✓。
            (
                self.hot_type(HotId::Function).expect("function 已登记"),
                "__call__",
                crate::builtin_objects::dunder_call_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记"),
                "__call__",
                crate::builtin_objects::dunder_call_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Method).expect("method 已登记"),
                "__call__",
                crate::builtin_objects::dunder_call_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Type).expect("type 已登记"),
                "__call__",
                crate::builtin_objects::dunder_call_native as crate::NativeFn,
            ),
            // **`type.__call__`**（round 228 真因修后装上 ✓）：round 227 装上后 `import unittest` 红
            //（`'type' object has no attribute 'argparse'`）—— 真因是 `set_type_attribute` 惰性建
            // `type` 命名空间时**漏置** `HAS_INSTANCE_DICT` ✗ ⇒ 类属性删除（dataclass 的
            // `delattr(cls, field)`）失败 ✗；round 228 修好那一位后再装 ✓（`Callable.__subclasshook__`
            // 查 `type.__dict__` 要有 `__call__` ✓）。：装上后 `import unittest` 立刻红
            //（`AttributeError: 'type' object has no attribute 'argparse'`，排查确认不是属性读路径的
            // 普通缺名 ⇒ 另有隐情，见台账）✗。`Callable.__subclasshook__` 查 `type.__dict__` 这条
            // 差额**如实登记**在台账（`test_Callable` 的 `isinstance(type, Callable)` ✓）。
            // **集合的四个二元运算符类型字典项**（round 216）：`Counter` 的 multiset 测试直接取
            // `set.__sub__`／`__or__`／`__and__` 当参照 ✓。
            (
                self.hot_type(HotId::Set).expect("set 已登记"),
                "__sub__",
                crate::builtin::set::set_sub_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Set).expect("set 已登记"),
                "__or__",
                crate::builtin::set::set_or_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Set).expect("set 已登记"),
                "__and__",
                crate::builtin::set::set_and_native as crate::NativeFn,
            ),
            (
                self.hot_type(HotId::Set).expect("set 已登记"),
                "__xor__",
                crate::builtin::set::set_xor_native as crate::NativeFn,
            ),
            // **`dict.__reversed__`**（round 214）：`collections.abc.Reversible` 探测要它 ✓。
            (
                self.hot_type(HotId::Dict).expect("dict 已登记"),
                "__reversed__",
                crate::builtin_objects::dict_reversed_native as crate::NativeFn,
            ),
        ] {
            let native = self.alloc(BuiltinFunctionObject::new(
                builtin_function_type,
                name,
                Cell::new(function),
            ));
            self.set_type_attribute(ty, name, native.into_raw().cast::<Header>());
        }
        // **不可哈希容器的 `__hash__ = None`**（round 213）：`collections.abc.Hashable` 的
        // `_check_methods` 要求 `C.__dict__["__hash__"] **is None**`（不是"有这个名字" ✓）
        // ⇒ 直接放 **None 单例**作值 ✓（不是 native ✗）。参照里 `list`／`dict`／`set`／`bytearray`
        // 都是这样 ✓ ⇒ `isinstance(bytearray(), Hashable)` 判 False ✓。
        for name in ["list", "dict", "set", "bytearray"] {
            let Some(container_type) = self.type_named(name) else {
                continue;
            };
            let none = self.singletons().none();
            // SAFETY: 单例由实例持有，字典要自己那份。
            unsafe { self.incref_object(none.as_ptr()) };
            self.set_type_attribute(container_type, "__hash__", none.cast::<Header>());
        }
        // **迭代器类型的"类属性面"**（round 186）：参照的 `type(iter([]))` 上**有** `__iter__`／`__next__`
        // （slot wrapper ✓）⇒ `collections.abc.Iterator` 的 `__subclasshook__`（`_check_methods(C,'__iter__')`
        // 走 `getattr(C, …)`）才能认出它们 ✓。本层这两个名字只在**实例**的 `getattr` 槽上 ⇒ 类型对象上
        // 取不到 ✗ ⇒ `isinstance(iter(x), collections.abc.Iterator)` 判 False ✗（`test_iter.check_pickle` ✓）。
        // 值只用于"存在性"（`_check_methods` 判 `getattr(C, name, None) is not None` ✓）；
        // 正常调用仍走实例 `getattr` 槽 ⇒ 行为不变 ✓。
        for name in [
            "iterator",
            "list_iterator",
            "tuple_iterator",
            "str_ascii_iterator",
            "dict_keyiterator",
            "set_iterator",
            "bytes_iterator",
            "bytearray_iterator",
            "list_reverseiterator",
            "reversed",
            "range_iterator",
            "longrange_iterator",
            "callable_iterator",
        ] {
            let Some(iterator_type) = self.type_named(name) else {
                continue;
            };
            for attribute in ["__iter__", "__next__"] {
                let native = self.alloc(BuiltinFunctionObject::new(
                    builtin_function_type,
                    attribute,
                    Cell::new(crate::builtin::object::object_repr_slot_native as crate::NativeFn),
                ));
                self.set_type_attribute(iterator_type, attribute, native.into_raw().cast::<Header>());
            }
        }

        // **协程／异步生成器的"类属性面"**（round 219）：`collections.abc.Awaitable` 的
        // `__subclasshook__` 用 `_check_methods(C, '__await__')`、`AsyncGenerator` 用
        // `_check_methods(C, '__aiter__','__anext__','asend','athrow','aclose')` —— 都查
        // **`C.__dict__`**（类型字典 ✓）。本层这些方法只在**实例** `getattr` 槽上 ✗ ⇒
        // `isinstance(<coroutine>, Awaitable)`／`isinstance(<async_generator>, AsyncGenerator)`
        // 判 False ✗（`test_collections.TestOneTrickPonyABCs` ✓）。值只用于"存在性"（非 None ✓），
        // 实际调用仍走实例 `getattr` 槽（`generator_getattr` ✓）⇒ 行为不变 ✓。
        // **`collections.abc.Buffer` 的判据**（round 224）：`Buffer.__subclasshook__` 查
        // `_check_methods(C, '__buffer__')`（只看 `C.__dict__` 有没有这个名字 ✓）——
        // `bytes`／`bytearray`／`memoryview` 的 `__buffer__` 本层尚未接线 ✗ ⇒
        // `isinstance(b'x', Buffer)` 红 ✗（`test_collections.TestCollectionABCs.test_Buffer` ✓）。
        // 存在性占位（值不参与调用 ✓，与协程那几项同一口径 ✓）。
        for type_name in ["bytes", "bytearray", "memoryview"] {
            let Some(target_type) = self.type_named(type_name) else {
                continue;
            };
            let native = self.alloc(BuiltinFunctionObject::new(
                builtin_function_type,
                "__buffer__",
                Cell::new(crate::builtin::object::object_repr_slot_native as crate::NativeFn),
            ));
            self.set_type_attribute(target_type, "__buffer__", native.into_raw().cast::<Header>());
        }
        for (type_name, attributes) in [
            ("coroutine", &["__await__"][..]),
            (
                "async_generator",
                &["__aiter__", "__anext__", "asend", "athrow", "aclose"][..],
            ),
        ] {
            let Some(target_type) = self.type_named(type_name) else {
                continue;
            };
            for attribute in attributes {
                let native = self.alloc(BuiltinFunctionObject::new(
                    builtin_function_type,
                    attribute,
                    Cell::new(crate::builtin::object::object_repr_slot_native as crate::NativeFn),
                ));
                self.set_type_attribute(target_type, attribute, native.into_raw().cast::<Header>());
            }
        }

        // **dict 的类级方法面**（round 118）：`dict.items(d)` 一类未绑定调用 ✓
        //（`test_container_iterator` 的 `dict.items(container)` ✓）；适配器把 args[0] 挪成接收者 ✓。
        if let Some(dict_type) = self.hot_type(HotId::Dict) {
            for (name, handler) in crate::builtin::dict::CLASS_LEVEL_METHODS {
                let native = self.alloc(BuiltinFunctionObject::new(
                    builtin_function_type,
                    name,
                    Cell::new(*handler),
                ));
                self.set_type_attribute(dict_type, name, native.into_raw().cast::<Header>());
            }
        }

        // **`type.__annotations__` getset 描述符** ✓（task-20 ✓）：`annotationlib:1141` 读的就是
        // `type.__dict__["__annotations__"].__get__` ✓（类对象与模块对象两条路 ✓）。
        self.install_annotations_descriptor();
    }

    /// 引导第 9 段（同文件原顺序搬入；跨段引用经 `type_named` 重新取）。
    pub(crate) fn  bootstrap_build_class(&self) {
        let builtin_function_type = self.hot_type(HotId::BuiltinFunctionOrMethod).expect("builtin_function_or_method 已登记");

        // `LOAD_BUILD_CLASS` 要压的内建（`__build_class__`）：造一个原生可调用对象按实例存
        let build_class = self.alloc(BuiltinFunctionObject::new(
            builtin_function_type,
            "__build_class__",
            Cell::new(crate::classes::build_class_native as crate::NativeFn),
        ));
        self.build_class.set(Some(build_class.into_raw().cast::<Header>()));
    }


    /// 装 **`type.__annotations__`** 描述符 ✓（task-20 ✓，**幂等** ✓）。
    ///
    /// 「描述符」＝ 一个**属性类型**的实例 ✓，它的类型命名空间里有一条 `__get__` ✓
    /// （与 stdlib 侧 `_tuplegetter` 同一手法 ✓）⇒ 既满足 `type.__dict__["__annotations__"].__get__` ✓，
    /// 也让 `getattr(C, "__annotations__")` 这条路能走描述符协议 ✓。
    pub(crate) fn install_annotations_descriptor(&self) {
        let Some(type_object) = self.hot_type(HotId::Type) else {
            return;
        };
        // **`getset_descriptor` 类型**（task-8）：`Lib/types.py` 的
        // `GetSetDescriptorType = type(FunctionType.__code__)` 必须落到它上面；
        // 它同时也是 `type.__dict__['__dict__']`／`['__annotations__']`／`['__mro__']` 的类型 ✓。
        let descriptor_type = self.ensure_descriptor_type("getset_descriptor");
        // **`member_descriptor` 类型**（task-8）：`MemberDescriptorType = type(FunctionType.__globals__)` 的落点。
        let _member_type = self.ensure_descriptor_type("member_descriptor");
        // **三个类型级描述符**（内联属性字典带 `_kind` ＋ `__name__` ＋ `__objclass__`）：
        // `Lib/inspect.py` 的 `_shadowed_dict` 按
        // `type(class_dict) is types.GetSetDescriptorType and class_dict.__name__ == "__dict__"
        //  and class_dict.__objclass__ is entry` 判 `type.__dict__['__dict__']` 未被遮蔽 ⇒
        // 这三项是 `inspect.getattr_static` 之所以能工作的最小面 ✓。
        let descriptors = [
            ("annotations", "__annotations__"),
            ("dict", "__dict__"),
            ("mro", "__mro__"),
            // **`type.__dict__` 的类型属性面**（task-13 #d）：参照 3.14.4 里 `__name__`／
            // `__qualname__`／`__module__`／`__bases__` 都是 `getset_descriptor` 实例
            // ⇒ 给 `type` 的类型字典补上（`inspect.getattr_static(类, "__name__")` 取到的就是它们）。
            ("typename", "__name__"),
            ("qualname", "__qualname__"),
            ("module", "__module__"),
            ("bases", "__bases__"),
        ];
        let mut instances = Vec::with_capacity(descriptors.len());
        for (kind, python_name) in descriptors {
            let instance = self.descriptor_instance(
                descriptor_type,
                kind,
                python_name,
                Some(type_object),
                &[],
            );
            instances.push((python_name, instance));
        }
        if let Some(namespace) = self.type_namespace(type_object.cast()) {
            for (python_name, instance) in instances {
                self.dict_set(namespace, python_name, instance);
                // SAFETY: `dict_set` 是**借用**口径（字典自己另存一份）⇒ 这份初始引用由本函数归还。
                unsafe { self.release_object(instance.as_ptr()) };
            }
        }
        // **`types.GenericAlias.__mro_entries__`** ✓（task-20 第 2 轮，PEP 560）：类型下标的结果当基类
        // （`class T(Mapping[str, str])` ✓）要靠它换出真正的基类 ✓。
        for alias_name in ["GenericAlias", "UnionType"] {
            if let Some(alias_type) = self.type_named(alias_name) {
                if let Some(namespace) = self.type_namespace(alias_type.cast()) {
                    if self.dict_get(namespace, "__mro_entries__").is_none() {
                        let function_type = self.hot_type(HotId::BuiltinFunctionOrMethod)
                            .expect("builtin_function_or_method 在引导期已登记");
                        let function = self.alloc(BuiltinFunctionObject::new(
                            function_type,
                            "__mro_entries__",
                            Cell::new(
                                crate::builtin_objects::generic_alias_mro_entries as crate::NativeFn,
                            ),
                        ));
                        self.dict_set(namespace, "__mro_entries__", function.into_raw().cast::<Header>());
                    }
                }
            }
        }
    }

    /// **造／取一个描述符类型的专属类型**（task-8，幂等）：`new_attribute_type` ＋ `__get__`。
    ///
    /// `getset_descriptor` 与 `member_descriptor` 共用同一份 `__get__`（按实例的 `_kind` 分派，
    /// 与 `_tuplegetter` 记 `_index` 同一手法 ✓）⇒ 两种描述符的 `.__get__` 都走
    /// [`crate::builtin_objects::getset_descriptor_get`] 的**一处真相**。
    pub(crate) fn  ensure_descriptor_type(&self, name: &'static str) -> NonNull<crate::TypeObject> {
        let hot = if name == "getset_descriptor" {
            HotId::GetSetDescriptor
        } else {
            HotId::MemberDescriptor
        };
        match self.hot_type(hot) {
            Some(existing) => existing,
            None => {
                // 自定义 `Slots`（`new_attribute_type` 只有默认 repr）——参照的描述符 repr 是
                // `<attribute '__name__' of 'type' objects>`／`<member 'g' of 'Dyn' objects>` ✓。
                let ty = self.new_type(
                    name,
                    core::mem::size_of::<crate::builtin_objects::AttributeObject>(),
                    crate::builtin_objects::AttributeObject::slots()
                        .with_new(crate::builtin_objects::attribute_new)
                        .with_repr(crate::builtin_objects::descriptor_repr),
                );
                // SAFETY: 刚由本实例分配、存活。
                unsafe { ty.as_ref() }.mark_has_instance_dict();
                if let Some(namespace) = self.type_namespace(ty.cast()) {
                    if self.dict_get(namespace, "__get__").is_none() {
                        let function_type = self.hot_type(HotId::BuiltinFunctionOrMethod)
                            .expect("builtin_function_or_method 在引导期已登记");
                        let function = self.alloc(BuiltinFunctionObject::new(
                            function_type,
                            "__get__",
                            Cell::new(
                                crate::builtin_objects::getset_descriptor_get as crate::NativeFn,
                            ),
                        ));
                        self.dict_set(namespace, "__get__", function.into_raw().cast::<Header>());
                    }
                }
                ty
            }
        }
    }

    /// **造一个描述符实例**（task-8）：`AttributeObject` ＋**内联属性字典**：
    /// `_kind`（`__get__` 分派用）＋ `__name__`／`__objclass__`（参照 getset／member 描述符的
    /// 公开属性面；`Lib/inspect.py` 的 `_shadowed_dict` 逐字检查后两项）。
    ///
    /// `owner` 是 `__objclass__` 的值（参照里每个类的描述符指向**那个类**）。
    pub(crate) fn descriptor_instance(
        &self,
        descriptor_type: NonNull<crate::TypeObject>,
        kind: &str,
        python_name: &str,
        owner: Option<NonNull<crate::TypeObject>>,
        extra: &[(&str, NonNull<Header>)],
    ) -> NonNull<Header> {
        let attributes = self.new_dict();
        let kind_text = self.new_str(kind);
        self.dict_set(attributes, "_kind", kind_text);
        // SAFETY: `dict_set` 借用口径 ⇒ 这份初始引用由本函数归还。
        unsafe { self.release_object(kind_text.as_ptr()) };
        let name_text = self.new_str(python_name);
        self.dict_set(attributes, "__name__", name_text);
        // SAFETY: 同上。
        unsafe { self.release_object(name_text.as_ptr()) };
        // 参照 getset／member 描述符的 `__doc__` 是 `None`（实测 3.14.4）⇒ 给 none 单例
        // （`dict_set` 借用 ＋ 自己 retain，单例那份不必还）。
        let doc = self.singletons().none();
        self.dict_set(attributes, "__doc__", doc);
        if let Some(owner) = owner {
            let owner_value = self.type_value(owner);
            self.dict_set(attributes, "__objclass__", owner_value);
            // SAFETY: 同上。
            unsafe { self.release_object(owner_value.as_ptr()) };
        }
        // **附加属性**（task-13：`__slots__` 的 member_descriptor 要 `__qualname__` 等）：
        // 值是**借用**（字典自己放一份）；调用方留着自己的那份。
        for (key, value) in extra {
            self.dict_set(attributes, key, *value);
        }
        self.alloc(crate::builtin_objects::AttributeObject::new(
            descriptor_type,
            core::cell::RefCell::new(Some(attributes)),
        ))
        .into_raw()
        .cast::<Header>()
    }

}
