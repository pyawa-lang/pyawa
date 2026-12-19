// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Instance {
    /// **数值加法**（`sum` 要用）：数值塔内给 `Some`（新引用），其余 `None`。
    pub fn add_values(&self, left: NonNull<Header>, right: NonNull<Header>) -> Option<NonNull<Header>> {
        let as_number = |object: NonNull<Header>| -> Option<(bool, f64)> {
            let ty = self.type_of(object);
            if let Some(value) = self.int_value(object) {
                if ty == self.singletons().int_type() || ty == self.singletons().bool_type() {
                    return Some((true, value as f64));
                }
            }
            if self.hot_type(HotId::Float) == Some(ty) {
                return Some((false, self.float_value(object)?));
            }
            None
        };
        // **`bytearray` 的拼接** ✓（第 643 轮）：任一操作数是 `bytearray` ⇒ 结果给 **`bytearray`** ✓
        //（参照口径 ✓）；另一侧要是 `bytes`／`bytearray` ✓。`re._compiler` 的 `data += chunk` 正需要它 ✓
        //（先前报 `unsupported operand type(s) for +: 'bytearray' and 'bytes'` ✗）。**只加这一支** ✗，
        // `bytes`／数值塔的既有行为一律不动 ✓。
        let name_of = |object: NonNull<Header>| self.type_name(self.type_of(object));
        if name_of(left) == "bytearray" || name_of(right) == "bytearray" {
            let mut bytes: Vec<u8> = Vec::new();
            for side in [left, right] {
                match name_of(side).as_str() {
                    "bytearray" => {
                        // SAFETY: 类型身份已确认，载荷就是 `BytearrayObject`。
                        let data = unsafe { &*side.as_ptr().cast::<crate::builtin_objects::BytearrayObject>() };
                        bytes.extend(data.value().iter().copied());
                    }
                    "bytes" => {
                        // SAFETY: 类型身份已确认。
                        let data = unsafe { &*side.as_ptr().cast::<crate::builtin_objects::BytesObject>() };
                        bytes.extend(data.value().iter().copied());
                    }
                    _ => return None,
                }
            }
            let ty = self.hot_type(HotId::ByteArray)?;
            return Some(
                self.alloc(crate::builtin_objects::BytearrayObject::new(
                    ty,
                    std::cell::RefCell::new(bytes),
                ))
                .into_raw()
                .cast::<Header>(),
            );
        }
        let (left_is_int, left_number) = as_number(left)?;
        let (right_is_int, right_number) = as_number(right)?;
        if left_is_int && right_is_int {
            return Some(self.new_int(left_number as i64 + right_number as i64));
        }
        Some(self.new_float(left_number + right_number))
    }

    /// 造一个 `int`（**任意精度载荷**，`TS-45`）——**新引用**。
    ///
    /// 装得下 `i64` 的走 [`Instance::new_int`]（于是 `OM-23` 的小整数单例照旧生效）；
    /// 大整数**不进单例表**（单例只覆盖 `-5..=256`）。
    pub fn new_int_value(&self, value: IntValue) -> NonNull<Header> {
        if let IntValue::Small(small) = value {
            return self.new_int(small);
        }
        self.alloc_int(value)
    }

    /// **造一个"空"的内部类型** ✓（第 288 轮）：给 stdlib 当**占位基类／占位类型**用 ✓
    /// （`_io` 的 `_IOBase` 一族与 `FileIO` 一族 ✓）。
    ///
    /// 为什么这个助手在**核心**：`CX-22` 说 stdlib **不许碰载荷布局** ✓ ⇒ 类型创建留在核心 ✓，
    /// stdlib 只拿"名字 ＋ 类型对象" ✓（`OM-11` 的 `dealloc` 是必填项 ⇒ 借 `PlainObject` 那一份 ✓）。
    ///
    /// **如实说** ✗：这类类型**没有** `new` 槽 ✓ ⇒ 实例化时按参照的"不能创建实例"报错 ✓、
    /// 方法面为空 ✓ —— 真正的 I/O 要走 `fs` 能力域 ✓（`P3-14` 的续 ✓）。
    pub fn new_bare_type(&self, name: &str) -> NonNull<TypeObject> {
        let leaked: &'static str = Box::leak(name.to_owned().into_boxed_str());
        self.alloc_type_raw(
            leaked,
            core::mem::size_of::<PlainObject>(),
            Slots::new(PlainObject::dealloc),
        )
    }

    /// **从十进制串造一个 `int`**（第 285 轮，常量池的大整数字面量那条路 ✓）——**新引用**。
    ///
    /// 装得下 `i64` 的**降级**走 [`Instance::new_int`] ✓（小整数单例照旧 ✓）；
    /// 串解析不了给 `None` ✓（常量池里的串由编译器保证合法 ✓，这里只是防御 ✓）。
    pub fn new_int_from_decimal(&self, text: &str) -> Option<NonNull<Header>> {
        let value = IntValue::from_decimal(text)?;
        Some(self.new_int_value(value))
    }

    /// **类型下标的结果** ✓（第 214 轮）：`list[int]` ✓ —— CPython 给 `types.GenericAlias` ✓。
    ///
    /// 用既有那一档（`AttributeObject` ＋ 实例字典 ✓）惰性建出同名类型 ✓，装两个字段：
    /// `__origin__`＝被下标的类型 ✓、`__args__`＝下标 ✓（`Lib/types.py` 只取 `type(...)` ✓）。
    /// **如实说** ✗：别名目前只是"**装得下**" ✓ —— 不参与 `isinstance`／参数检查 ✓（随 `P3-*` 再接 ✓）。
    /// **类型 `|` 的结果** ✓（第 214 轮）：`int | str` ✓ —— CPython 给 `types.UnionType` ✓。
    ///
    /// 同样用"`AttributeObject` ＋ 实例字典"那一档惰性建出 ✓，装 `__args__`＝两元的 `tuple` ✓。
    /// **如实说** ✗：联合目前只是"**装得下**" ✓（不参与 `isinstance`／匹配 ✓，随 `P3-*` 再接 ✓）。
    pub fn new_union_type(&self, left: NonNull<Header>, right: NonNull<Header>) -> NonNull<Header> {
        let union_type = self.hot_type(HotId::UnionType)
            .unwrap_or_else(|| self.new_attribute_type("UnionType"));
        let object = self
            .alloc(crate::builtin_objects::AttributeObject::new(
                union_type,
                core::cell::RefCell::new(Some(self.new_dict())),
            ))
            .into_raw()
            .cast::<Header>();
        // 两元 `tuple` ✓（`new_tuple` 接管传入的引用 ✓）。
        let args = self.new_tuple(vec![left, right]);
        crate::executor::runtime::discard_exec_result(
            self,
            self.set_attribute_value(object, "__args__", args),
        );
        unsafe { self.release_object(args.as_ptr()) };
        object
    }

    pub fn new_generic_alias(&self, origin: NonNull<Header>, args: NonNull<Header>) -> NonNull<Header> {
        let alias_type = self.hot_type(HotId::GenericAlias)
            .unwrap_or_else(|| self.new_attribute_type("GenericAlias"));
        // **`__mro_entries__` 随第一次造别名装上** ✓（task-20 第 2 轮 ✓）：引导期那遍可能还没建
        // `GenericAlias` 类型 ✗ ⇒ 这里**幂等**补 ✓（`class T(Mapping[str, str])` 靠它换基类 ✓）。
        if let Some(namespace) = self.type_namespace(alias_type.cast()) {
            if self.dict_get(namespace, "__mro_entries__").is_none() {
                let function_type = self.hot_type(HotId::BuiltinFunctionOrMethod)
                    .expect("builtin_function_or_method 在引导期已登记");
                let function = self.alloc(crate::builtin_objects::BuiltinFunctionObject::new(
                    function_type,
                    "__mro_entries__",
                    core::cell::Cell::new(
                        crate::builtin_objects::generic_alias_mro_entries as crate::NativeFn,
                    ),
                ));
                self.dict_set(namespace, "__mro_entries__", function.into_raw().cast::<Header>());
            }
            // **`__getattr__` 也随第一次造别名装上** ✓（task-24 尾件 ✓）：别名缺属性转给
            // `__origin__` ✓（参照 `_GenericAlias` ✓）—— `Lib/typing.py` 的 `_ProtocolMeta.__new__`
            // 读 `base.__name__` 靠它 ✓。
            // **`__eq__`**（round 222）：`list[int] == list[int]` ✓（比 `__origin__`／`__args__`）。
            if self.dict_get(namespace, "__eq__").is_none() {
                let function_type = self.hot_type(HotId::BuiltinFunctionOrMethod)
                    .expect("builtin_function_or_method 在引导期已登记");
                let function = self.alloc(crate::builtin_objects::BuiltinFunctionObject::new(
                    function_type,
                    "__eq__",
                    core::cell::Cell::new(
                        crate::builtin_objects::generic_alias_eq as crate::NativeFn,
                    ),
                ));
                self.dict_set(namespace, "__eq__", function.into_raw().cast::<Header>());
            }
            // **`__call__` 也随第一次造别名装上**（round 216）：`Group[int, list[int]](1,[2])` ✓。
            if self.dict_get(namespace, "__call__").is_none() {
                let function_type = self.hot_type(HotId::BuiltinFunctionOrMethod)
                    .expect("builtin_function_or_method 在引导期已登记");
                let function = self.alloc(crate::builtin_objects::BuiltinFunctionObject::new(
                    function_type,
                    "__call__",
                    core::cell::Cell::new(
                        crate::builtin_objects::generic_alias_call as crate::NativeFn,
                    ),
                ));
                self.dict_set(namespace, "__call__", function.into_raw().cast::<Header>());
            }
            if self.dict_get(namespace, "__getattr__").is_none() {
                let function_type = self.hot_type(HotId::BuiltinFunctionOrMethod)
                    .expect("builtin_function_or_method 在引导期已登记");
                let function = self.alloc(crate::builtin_objects::BuiltinFunctionObject::new(
                    function_type,
                    "__getattr__",
                    core::cell::Cell::new(
                        crate::builtin_objects::generic_alias_getattr as crate::NativeFn,
                    ),
                ));
                self.dict_set(namespace, "__getattr__", function.into_raw().cast::<Header>());
            }
        }
        let object = self
            .alloc(crate::builtin_objects::AttributeObject::new(
                alias_type,
                core::cell::RefCell::new(Some(self.new_dict())),
            ))
            .into_raw()
            .cast::<Header>();
        // `set_attribute_value` 收**借用** ✓ ⇒ 不额外加减 ✓。
        crate::executor::runtime::discard_exec_result(
            self,
            self.set_attribute_value(object, "__origin__", origin),
        );
        // **`__args__` 恒是 `tuple`**（round 224 重落 round 222 的本体 ✓）：参照
        // `list[int].__args__ == (int,)` ✓（`Group[int, list[int]].__args__ == (int, list[int])` ✓）；
        // round 222 版曾被误判为"堆损坏源"撤回 —— round 224 查明真凶是
        // `generic_alias_call` 的实参**双重释放**（见 `formatting.rs` 的注释 ✓）：
        // 包元组只是让 `test_non_generic_subscript` 首次走到别名调用那行、从而**暴露**了它 ✓。
        // 引用账：`new_tuple` 吃**新引用** ⇒ 先补一份；`set_attribute_value` 收借用、自己再计一份 ✓
        // ⇒ 装完还掉构造器这份 ✓。
        if self.tuple_items(args).is_some() {
            crate::executor::runtime::discard_exec_result(
            self,
            self.set_attribute_value(object, "__args__", args),
        );
        } else {
            unsafe { self.incref_object(args.as_ptr()) };
            let args_tuple = self.new_tuple(vec![args]);
            crate::executor::runtime::discard_exec_result(
            self,
            self.set_attribute_value(object, "__args__", args_tuple),
        );
            unsafe { self.release_object(args_tuple.as_ptr()) };
        }
        object
    }

    /// 造一个 `tuple`（元素是**新引用**，由元组接手）——**新引用**。
    /// 造一个 `itertools.repeat` 迭代器（**新引用**）。
    ///
    /// `value` 是**借用**入参——构造器自己新增一份引用（stdlib 侧是 `forbid(unsafe_code)`，
    /// 不能自己 `incref`）。`remaining < 0` 表示无限。
    pub fn new_repeat_iterator(&self, value: NonNull<Header>, remaining: i64) -> NonNull<Header> {
        // SAFETY: 调用方按 `OM-16` 保证 value 存活。
        unsafe { self.incref_object(value.as_ptr()) };
        let ty = self.hot_type(HotId::Repeat).expect("引导期已登记 repeat 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Repeat {
                value,
                remaining,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个 `itertools.islice` 迭代器（**新引用**）。
    ///
    /// **借用**入参（构造器自己加一份引用）——三个 `itertools` 构造器统一这条约定，
    /// 调用方始终保留自己那份（stdlib 侧用安全的 `Instance::release` 还）。
    /// `inner` 必须是本层认的迭代器（`executor::iter::iter_value` 交出来的就是）。
    pub fn new_islice_iterator(
        &self,
        inner: NonNull<Header>,
        start: i64,
        stop: i64,
        step: i64,
    ) -> NonNull<Header> {
        // SAFETY: 调用方保证 inner 存活。
        unsafe { self.incref_object(inner.as_ptr()) };
        let ty = self.hot_type(HotId::Islice).expect("引导期已登记 islice 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Islice {
                inner,
                start,
                position: 0,
                stop,
                step,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个 `itertools.takewhile`／`dropwhile`／`filterfalse` 迭代器（**新引用**）。
    ///
    /// `inner` 与 `predicate` 都是**借用**入参（构造器各加一份引用）。
    pub fn new_filter_like_iterator(
        &self,
        mode: u8,
        inner: NonNull<Header>,
        predicate: NonNull<Header>,
    ) -> NonNull<Header> {
        // SAFETY: 调用方保证两者存活。
        unsafe {
            self.incref_object(inner.as_ptr());
            self.incref_object(predicate.as_ptr());
        }
        let name = match mode {
            0 => "takewhile",
            1 => "dropwhile",
            _ => "filterfalse",
        };
        let ty = self
            .type_named(name)
            .unwrap_or_else(|| panic!("引导期已登记 {name} 类型"));
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::FilterLike {
                inner,
                predicate,
                mode,
                state: false,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个 `itertools.compress` 迭代器（**新引用**；两个入参都**借用**）。
    pub fn new_compress_iterator(
        &self,
        data: NonNull<Header>,
        selectors: NonNull<Header>,
    ) -> NonNull<Header> {
        // SAFETY: 调用方保证两者存活。
        unsafe {
            self.incref_object(data.as_ptr());
            self.incref_object(selectors.as_ptr());
        }
        let ty = self.hot_type(HotId::Compress)
            .expect("引导期已登记 compress 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Compress {
                data,
                selectors,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个 `itertools.combinations` 迭代器（**新引用**；两个入参都**借用**）。
    pub fn new_combinations_iterator(
        &self,
        pool: NonNull<Header>,
        r: i64,
        replace: bool,
    ) -> NonNull<Header> {
        // SAFETY: 调用方保证 pool 存活。
        unsafe { self.incref_object(pool.as_ptr()) };
        let indices = self.new_list(Vec::new());
        let name = if replace {
            "combinations_with_replacement"
        } else {
            "combinations"
        };
        let ty = self
            .type_named(name)
            .unwrap_or_else(|| panic!("引导期已登记 {name} 类型"));
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Combinations {
                pool,
                r,
                indices,
                started: false,
                done: false,
                replace,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个 `itertools.product` 迭代器（**新引用**；`pools` **借用**）。
    pub fn new_product_iterator(&self, pools: NonNull<Header>) -> NonNull<Header> {
        // SAFETY: 调用方保证 pools 存活。
        unsafe { self.incref_object(pools.as_ptr()) };
        let indices = self.new_list(Vec::new());
        let ty = self.hot_type(HotId::Product).expect("引导期已登记 product 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Product {
                pools,
                indices,
                started: false,
                done: false,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个 `itertools.permutations` 迭代器（**新引用**；`pool` **借用**）。
    pub fn new_permutations_iterator(&self, pool: NonNull<Header>, r: i64) -> NonNull<Header> {
        // SAFETY: 调用方保证 pool 存活。
        unsafe { self.incref_object(pool.as_ptr()) };
        let indices = self.new_list(Vec::new());
        let ty = self.hot_type(HotId::Permutations)
            .expect("引导期已登记 permutations 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Permutations {
                pool,
                r,
                indices,
                started: false,
                done: false,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个 `itertools.zip_longest` 迭代器（**新引用**；两个入参都**借用**）。
    ///
    /// `iterators` 是一个 `list`，元素都是迭代器（模块面先用 `iter_value` 造好）。
    /// 造一个 `zip` 迭代器 ✓（第 229 轮；**新引用** ✓；`iterators` **借用** ✓）。
    pub fn new_zip_iterator(&self, iterators: NonNull<Header>) -> NonNull<Header> {
        // SAFETY: 调用方保证 iterators 存活。
        unsafe { self.incref_object(iterators.as_ptr()) };
        let ty = self.hot_type(HotId::Zip).expect("引导期已登记 zip 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Zip { iterators }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个内建 **`map`** 迭代器（`P3-41` round 41；**新引用**；两个入参都**借用**）。
    ///
    /// `iterators` 是一个 `list`，元素都是迭代器（模块面先用 `iter_object` 造好 ✓）。
    pub fn new_map_iterator(
        &self,
        function: NonNull<Header>,
        iterators: NonNull<Header>,
    ) -> NonNull<Header> {
        // SAFETY: 调用方保证两者存活。
        unsafe {
            self.incref_object(function.as_ptr());
            self.incref_object(iterators.as_ptr());
        }
        let ty = self.hot_type(HotId::Map).expect("引导期已登记 map 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Map {
                function,
                iterators,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个内建 **`filter`** 迭代器（**新引用**；两个入参都**借用**；`predicate` 可以是 `None`）。
    pub fn new_filter_iterator(
        &self,
        predicate: NonNull<Header>,
        inner: NonNull<Header>,
    ) -> NonNull<Header> {
        // SAFETY: 调用方保证两者存活。
        unsafe {
            self.incref_object(predicate.as_ptr());
            self.incref_object(inner.as_ptr());
        }
        let ty = self.hot_type(HotId::Filter).expect("引导期已登记 filter 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Filter {
                predicate,
                inner,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    pub fn new_zip_longest_iterator(
        &self,
        iterators: NonNull<Header>,
        fillvalue: NonNull<Header>,
    ) -> NonNull<Header> {
        // SAFETY: 调用方保证两者存活。
        unsafe {
            self.incref_object(iterators.as_ptr());
            self.incref_object(fillvalue.as_ptr());
        }
        let ty = self.hot_type(HotId::ZipLongest)
            .expect("引导期已登记 zip_longest 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::ZipLongest {
                iterators,
                fillvalue,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个 `itertools.pairwise` 迭代器（**新引用**；`inner` **借用**）。
    pub fn new_pairwise_iterator(&self, inner: NonNull<Header>) -> NonNull<Header> {
        // SAFETY: 调用方保证 inner 存活。
        unsafe { self.incref_object(inner.as_ptr()) };
        let ty = self.hot_type(HotId::Pairwise)
            .expect("引导期已登记 pairwise 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Pairwise {
                inner,
                previous: None,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个 `itertools.batched` 迭代器（**新引用**；`inner` **借用**）。
    pub fn new_batched_iterator(&self, inner: NonNull<Header>, size: i64) -> NonNull<Header> {
        // SAFETY: 调用方保证 inner 存活。
        unsafe { self.incref_object(inner.as_ptr()) };
        let ty = self.hot_type(HotId::Batched)
            .expect("引导期已登记 batched 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Batched {
                inner,
                size,
                done: false,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个 `itertools.cycle` 迭代器（**新引用**；`inner` **借用**）。
    pub fn new_cycle_iterator(&self, inner: NonNull<Header>) -> NonNull<Header> {
        // SAFETY: 调用方保证 inner 存活。
        unsafe { self.incref_object(inner.as_ptr()) };
        let cache = self.new_list(Vec::new());
        let ty = self.hot_type(HotId::Cycle).expect("引导期已登记 cycle 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Cycle {
                inner,
                cache,
                filling: true,
                index: 0,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个 `itertools.accumulate` 迭代器（**新引用**；两个入参都**借用**）。
    pub fn new_accumulate_iterator(
        &self,
        inner: NonNull<Header>,
        function: Option<NonNull<Header>>,
    ) -> NonNull<Header> {
        // SAFETY: 调用方保证它们存活。
        unsafe {
            self.incref_object(inner.as_ptr());
            if let Some(value) = function {
                self.incref_object(value.as_ptr());
            }
        }
        let ty = self.hot_type(HotId::Accumulate)
            .expect("引导期已登记 accumulate 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Accumulate {
                inner,
                function,
                total: None,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个 `itertools.starmap` 迭代器（**新引用**；两个入参都**借用**）。
    pub fn new_starmap_iterator(
        &self,
        inner: NonNull<Header>,
        function: NonNull<Header>,
    ) -> NonNull<Header> {
        // SAFETY: 调用方保证两者存活。
        unsafe {
            self.incref_object(inner.as_ptr());
            self.incref_object(function.as_ptr());
        }
        let ty = self.hot_type(HotId::Starmap)
            .expect("引导期已登记 starmap 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Starmap {
                inner,
                function,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个 `itertools.chain` 迭代器（**新引用**）。
    ///
    /// `outer` 是**借用**入参（构造器自己加一份引用）：一个"逐个吐可迭代对象"的迭代器
    /// （`chain(*args)` 由模块面把参数收进 list 再 `iter_value` 得到它）。
    pub fn new_chain_iterator(&self, outer: NonNull<Header>) -> NonNull<Header> {
        // SAFETY: 调用方保证 outer 存活。
        unsafe { self.incref_object(outer.as_ptr()) };
        let ty = self.hot_type(HotId::Chain).expect("引导期已登记 chain 类型");
        self.alloc(crate::builtin_objects::ItStateObject::new(
            ty,
            core::cell::Cell::new(crate::builtin_objects::ItStateKind::Chain {
                outer,
                current: None,
            }),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个 `itertools.count` 迭代器（**新引用**；`SPEC-c-modules.md` §5.2.6）。
    ///
    /// `current` 是**下一个**要吐的值。只含整数 ⇒ 不持对象引用。
    pub fn new_count_iterator(&self, current: i64, step: i64) -> NonNull<Header> {
        let ty = self.hot_type(HotId::Count).expect("引导期已登记 count 类型");
        self.alloc(crate::builtin_objects::CountIteratorObject::new(
            ty,
            core::cell::Cell::new(current),
            core::cell::Cell::new(step),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// 造一个**实例带属性字典**的类型（用户类的实例就是这样）。
    ///
    /// 载荷用 [`AttributeObject`]（`TS-43`：布局自选），并置 [`crate::HAS_INSTANCE_DICT`]；
    /// 执行器据此决定 `STORE_ATTR` 往哪写。`object()` 自己**不**带字典——与参照实现一致。
    pub fn new_attribute_type(&self, name: &'static str) -> NonNull<TypeObject> {
        let ty = self.new_type(
            name,
            core::mem::size_of::<AttributeObject>(),
            AttributeObject::slots().with_new(crate::builtin_objects::attribute_new),
        );
        // SAFETY: ty 由注册表持有。
        unsafe { ty.as_ref() }.mark_has_instance_dict();
        ty
    }
}

/// **`mappingproxy` 的构造**（round 112）：`types.MappingProxyType = type(type.__dict__)` ✓ ——
/// 参照的 `type.__dict__` 是 **mappingproxy** 对象 ✓；本层先前直接交命名空间 dict ✗ ⇒
/// `type(type.__dict__)` 得到 **dict** ✗ ⇒ `pprint._dispatch` 里 `mappingproxy.__repr__` 覆盖了
/// `dict.__repr__` 的条目 ⇒ **每个 dict 都走 mappingproxy 的打印分支** ⇒ 无限递归 ✗
/// （`test_pprint` 一团 RecursionError ✓）。
///
/// 口径：载荷**照样是 `DictObject`**（MRO 里把 `dict` 作为基类 ⇒ 方法面／下标／`len` 全可用 ✓）；
/// 构造时**复制**一份条目（参照是**只读视图**；本层如实登记为"快照"，写操作不会回写底层 ✓）。
#[allow(unsafe_code)]
pub unsafe fn mappingproxy_new(
    class: NonNull<crate::TypeObject>,
    args: &[NonNull<Header>],
    instance: &Instance,
) -> Result<NonNull<Header>, crate::ExecError> {
    let Some(source) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "mappingproxy() takes exactly one argument",
        ));
    };
    let Some(source_entries) = instance.dict_entries(source) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "mappingproxy() argument must be a mapping",
        ));
    };
    let entries: Vec<(NonNull<Header>, NonNull<Header>)> = source_entries
        .into_iter()
        .map(|(key, value)| {
            // SAFETY: 借用视图 ⇒ 新字典各持一份。
            unsafe {
                instance.incref_object(key.as_ptr());
                instance.incref_object(value.as_ptr());
            }
            (key, value)
        })
        .collect();
    let proxy = instance
        .alloc(DictObject::new(class, core::cell::RefCell::new(entries)))
        .into_raw()
        .cast::<Header>();
    // **记来源类型**（round 114）：`copy()`／`repr` 要还原（`OrderedDict`／`dict`）✓。
    let source_type = instance.type_of(source);
    if Some(source_type) != instance.hot_type(HotId::Dict) {
        instance.register_mappingproxy_source(proxy, source_type);
    }
    Ok(proxy)
}

