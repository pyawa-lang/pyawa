//! `Instance` 的迭代/取值/转换域方法（从 `instance.rs` 整体搬来，纯移动、零逻辑改动）。
//!
//! 子模块看得见父模块的私有字段 ⇒ `use super::*;` 即可 ✓。

use crate::HotId;
use super::*;

impl Instance {
    /// **迭代协议**的公开入口：把对象摊成一批**新引用**（`min`／`max`／`sorted` 要用）。
    ///
    /// 认：`list`／`tuple`／`str`（逐字符）／`dict`（逐**键**）／`set`。
    /// 不认识就给 `None`——**不猜**：调用方据此报参照实现那条
    /// `TypeError: 'int' object is not iterable`（实测）。
    ///
    /// **返回 `Result`**（round 58）：迭代过程中抛的异常必须**原样传给调用方** ✓ ——
    /// 先前 `Err(_) => break` 把 `(broken() for …)` 这类生成器里抛的错**吞成"提前结束"** ✗
    /// ⇒ `list(g)`／`sum(g)`／`f(*g)` 静默少元素甚至反手报"缺位置实参"✗（`test_extcall` 的
    /// `TypeError: myerror` 用例 ✓）。`Ok(None)` 仍表示"根本不是可迭代"。
    pub fn iterable_items(
        &self,
        object: NonNull<Header>,
    ) -> Result<Option<Vec<NonNull<Header>>>, ExecError> {
        // SAFETY: object 是存活对象。
        let ty = unsafe { object.as_ref() }.ty();
        let owned = |value: NonNull<Header>| {
            // SAFETY: value 由容器持有，存活；调用方要自己那份。
            unsafe { self.incref_object(value.as_ptr()) };
            value
        };
        if self.hot_type(HotId::List) == Some(ty) {
            // SAFETY: 类型身份已确认。
            let list = unsafe { &*object.as_ptr().cast::<ListObject>() };
            return Ok(Some(list.items().into_iter().map(owned).collect()));
        }
        if self.hot_type(HotId::Tuple) == Some(ty) {
            // SAFETY: 同上。
            let tuple = unsafe { &*object.as_ptr().cast::<TupleObject>() };
            return Ok(Some(tuple.items().iter().copied().map(owned).collect()));
        }
        if ty == self.singletons().str_type() {
            // P3-38 S2c：按**码点**取元素（含孤立代理也各给一个单字符对象 ✓；不再经 `value()` ⇒ 不 panic ✓）
            let Some(points) = self.str_code_point_vec(object) else {
                return Ok(None);
            };
            return Ok(Some(
                points
                    .into_iter()
                    .map(|point| self.new_str_code_point(point))
                    .collect(),
            ));
        }
        if Some(ty) == self.hot_type(HotId::Dict) {
            // SAFETY: 同上。
            let dict = unsafe { &*object.as_ptr().cast::<DictObject>() };
            return Ok(Some(dict.entries().into_iter().map(|(key, _)| owned(key)).collect()));
        }
        // **`frozenset` 与 `set` 同载荷** ✓（第 236 轮）⇒ 迭代这条也一并认 ✓。
        if Some(ty) == self.hot_type(HotId::Set) || Some(ty) == self.hot_type(HotId::FrozenSet) {
            // SAFETY: 同上。
            let set = unsafe { &*object.as_ptr().cast::<SetObject>() };
            return Ok(Some(set.items().into_iter().map(owned).collect()));
        }
        // **迭代器对象**（第 137 轮）：`list(itertools.repeat(5, 3))`／`list(x for x in y)` 这类
        // 都要能消费 ✓ ⇒ 复用执行器那份 `advance`（内建迭代器 ＋ `__next__` 协议 ✓ **一处真相** ✓）；
        // 既不是迭代器也不是可迭代 ⇒ `None`（调用方照常报"不是可迭代" ✓）。
        // **先走迭代协议** ✓（第 627 轮真 bug 修 ✗）：`iter()` 认所有带 `__iter__` 的类型 ✓ ——
        // 包括由类型 **`getattr` 槽**动态给 `__iter__` 的 `range` ✓；先前直接拿
        // `runtime::advance(self, object)` ✗（只认内建迭代器 ✓）⇒ `sum(range(4))` 报
        // `TypeError: 'range' object is not iterable` ✗（本轮 `range_builtin` 对拍实测 ✓）。
        // **区分「不是可迭代」与「迭代协议自己抛错」** ✓（round 58）：
        // `iter_value` 对**两种**情况都回 `Err(Raised TypeError)` —— 直接拿它当"不可迭代"会把用户
        // `__iter__` 里抛的错吞成 "argument after * must be an iterable" ✗（`test_extcall` 的
        // `g(*BrokenIterable1())` ⇒ 应原样传 `myerror` ✓）。这里先看**协议是否存在**：
        // 有 `__iter__`（含类型 `getattr` 槽给的）或旧式 `__getitem__` ⇒ 异常原样上抛 ✓；
        // 都没有 ⇒ `Ok(None)`（调用方报参照那条 "not iterable" ✓）。
        let iterator = match crate::executor::iter_value(self, object) {
            Ok(iterator) => iterator,
            Err(error) => {
                // **探测失败的异常要还**（round 171 真泄漏修 ✗）：`.is_ok()` 先前把 Err 直接丢 ⇒
                // 每探一次漏一颗 `AttributeError`（`*args` 展开／`iter()` 回退路径 ✓）。
                let has_iter = match crate::executor::attribute::attribute_lookup_special(
                    self,
                    object,
                    "__iter__",
                ) {
                    Ok(_) => true,
                    Err(error) => {
                        crate::executor::attribute::discard_attribute_error(self, &error);
                        false
                    }
                };
                let has_getitem = match crate::executor::attribute_lookup(self, object, "__getitem__") {
                    Ok(_) => true,
                    Err(error) => {
                        crate::executor::attribute::discard_attribute_error(self, &error);
                        false
                    }
                };
                if has_iter || has_getitem {
                    return Err(error);
                }
                // **`iter_value` 的 `Err(Raised)` 这份引用必须还**（task-14 #f）：本函数把它当
                // "不是可迭代"的信号吞掉 ⇒ 上面两颗探针（`__iter__`／`__getitem__` 的
                // AttributeError）已各自 `discard_attribute_error` ✓，但**原始那颗**（`iter_value`
                // 报的 `TypeError`，`raise()` 给 `Err` 与 `pending` 各一份）不还就每探一次漏一颗
                // —— 实测 `f(*Plain())` ×2 万 ⇒ `tb_created−tb_freed` 净增 2 万（`PYAWA_GC_LOG`）。
                // 病根（round 195 的 `mappingproxy_live` 陈旧登记）已修 ⇒ 这里可以安全
                // `discard_error`（释放 `Err` 那份 ＋ 若 `pending` 仍是它则清槽，与
                // `discard_attribute_error` 同一处真相）。
                crate::executor::runtime::discard_error(self, &error);
                return Ok(None);
            }
        };
        let mut items = Vec::new();
        loop {
            // **每 4096 个元素查一次配额**（`OM-3` 扩）：`list(range(10**9))` 这类大块来源
            // 在**收集循环里**就停手（否则等指令边界时宿主已被吃满 ✗）。
            if items.len() & 0xFFF == 0 {
                self.enforce_memory_quota()?;
            }
            match crate::executor::runtime::advance(self, iterator) {
                Ok(Some(item)) => items.push(item),
                Ok(None) => break,
                Err(error) => {
                    // 出错 ⇒ 迭代器与**已收的项**都归还，异常原样上抛 ✓（round 58）。
                    // SAFETY: 这些引用都归本函数。
                    unsafe {
                        self.release_object(iterator.as_ptr());
                        for item in &items {
                            self.release_object(item.as_ptr());
                        }
                    }
                    return Err(error);
                }
            }
        }
        // SAFETY: iterator 是本函数刚拿到的**新引用** ✓。
        unsafe { self.release_object(iterator.as_ptr()) };
        Ok(Some(items))
    }

    /// 是不是 `bool`（`True`／`False` 是 `int` 的子类，别的地方要分开判）。
    /// `bool` 的**值**（不是 `bool` 就给 `None`）。
    /// **迭代推进**（第 142 轮）：直接复用执行器那份（`executor::runtime::advance` ✓ **一处真相** ✓）——
    /// 内建 `next()` 要的就是它 ✓。
#[inline]
    pub fn advance_iterator(
        &self,
        object: NonNull<Header>,
    ) -> Result<Option<NonNull<Header>>, ExecError> {
        crate::executor::runtime::advance(self, object)
    }

    /// **取迭代器**（第 142 轮）：直接复用执行器那份（`executor::iter::iter_value` ✓ **一处真相** ✓）——
    /// 内建 `iter()` 要的就是它 ✓（`iter(迭代器) is 它自己` ✓ 由那份实现保证 ✓）。
    pub fn iter_object(&self, object: NonNull<Header>) -> Result<NonNull<Header>, ExecError> {
        crate::executor::iter::iter_value(self, object)
    }

    /// 把对象当**类型对象**看（是就给 `Some`，否则 `None`）。
    pub fn as_type(&self, object: NonNull<Header>) -> Option<NonNull<TypeObject>> {
        if !self.is_type_object(object) {
            return None;
        }
        // SAFETY: 对象就是类型对象（类型身份已确认）。
        Some(unsafe { NonNull::new_unchecked(object.as_ptr().cast::<TypeObject>()) })
    }

    pub fn bool_value(&self, object: NonNull<Header>) -> Option<bool> {
        if !self.is_bool(object) {
            return None;
        }
        // SAFETY: 类型身份已确认。
        // SAFETY: 类型身份已确认。
        Some(unsafe { &*object.as_ptr().cast::<BoolObject>() }.value)
    }

    pub fn index_value(&self, object: NonNull<Header>) -> Result<Option<i64>, ExecError> {
        if let Some(value) = self.int_value(object) {
            return Ok(Some(value));
        }
        let method = match crate::executor::attribute::attribute_optional(self, object, "__index__") {
            Ok(Some(method)) => method,
            // 没有这个方法、或取属性出错 ⇒ 如实"不是整数" ✓（由调用方报 TypeError ✓）
            Ok(None) => return Ok(None),
            Err(error) => {
                // **探针丢异常要还引用**（round 198 真泄漏修 ✗）。
                crate::executor::runtime::discard_error(self, &error);
                return Ok(None);
            }
        };
        let result = crate::executor::call::call_value(self, method, &[], &[]);
        // SAFETY: method 是新引用。
        unsafe { self.release_object(method.as_ptr()) };
        match result {
            Ok(value) => {
                let number = self.int_value(value);
                // SAFETY: value 是新引用。
                unsafe { self.release_object(value.as_ptr()) };
                Ok(number)
            }
            Err(error) => {
                // **调用失败也要还异常引用**（round 198 真泄漏修 ✗）。
                crate::executor::runtime::discard_error(self, &error);
                Ok(None)
            }
        }
    }

    /// 读浮点载荷（`float` 才算；别的给 `None`）。
    pub fn float_value(&self, object: NonNull<Header>) -> Option<f64> {
        if self.type_of(object) == self.hot_type(HotId::Float)
            .expect("float 已登记")
        {
            // SAFETY: 类型身份已确认。
            return Some(unsafe { &*object.as_ptr().cast::<FloatObject>() }.value);
        }
        None
    }

    /// **复数载荷**（task-30）：`(real, imag)`；不是**恰好** `complex` 类型就 `None` ✓。
    ///
    /// 与 [`Self::float_value`]／[`Self::int_of`] 同一口径（恰类型；Python 子类的载荷面另说 ✓）。
    pub fn complex_value(&self, object: NonNull<Header>) -> Option<(f64, f64)> {
        if self.type_of(object) == self.hot_type(HotId::Complex).expect("complex 已登记") {
            // SAFETY: 类型身份已确认 ⇒ 载荷是 `ComplexObject`（`TS-43` 布局自选 ✓）。
            let value = unsafe { &*object.as_ptr().cast::<crate::builtin_objects::ComplexObject>() };
            return Some((value.real(), value.imag()));
        }
        None
    }

    /// 两个值的**序**（`min`／`max`／`sorted` 要用）：数值塔按数比、两个 `str` 按字典序。
    ///
    /// 其余给 `None`——调用方据此报参照实现那条
    /// `TypeError: '<' not supported between instances of 'str' and 'int'`（实测）。
    /// **两个 `str` 的码点序比较**（Task-66：含孤立代理也照码点比 ✓；不是两个恰 `str` ⇒ `None`）。
    ///
    /// 口径：逐**码点**比较（代理各算 1 个码点 ✓，U+D800 < U+DFFF ✓），一方是另一方前缀 ⇒ 短的更小 ✓。
    /// **合法 UTF-8 快速路径**：UTF-8 的字节序与码点序**保序一致**（前缀关系也一致 ✓）⇒
    /// 直接 `str::cmp`——与旧的 `String::cmp` 逐字节相同 ⇒ 合法字符串行为零变化 ✓。
    /// 含孤立代理 ⇒ 走 [`crate::wtf8::code_points`] 逐码点比（不做字节捷径，代理的 3 字节形式
    /// 虽也保序，但显式按码点更不容易在边界上出错 ✓）。
    pub fn str_order_cmp(
        &self,
        left: NonNull<Header>,
        right: NonNull<Header>,
    ) -> Option<core::cmp::Ordering> {
        let text_type = self.singletons().str_type();
        if self.type_of(left) != text_type || self.type_of(right) != text_type {
            return None;
        }
        let left_bytes = self.str_wtf8_bytes(left)?;
        let right_bytes = self.str_wtf8_bytes(right)?;
        if let (Ok(left_text), Ok(right_text)) = (
            core::str::from_utf8(left_bytes),
            core::str::from_utf8(right_bytes),
        ) {
            return Some(left_text.cmp(right_text));
        }
        let mut left_points = crate::wtf8::code_points(left_bytes);
        let mut right_points = crate::wtf8::code_points(right_bytes);
        loop {
            match (left_points.next(), right_points.next()) {
                (None, None) => return Some(core::cmp::Ordering::Equal),
                (None, Some(_)) => return Some(core::cmp::Ordering::Less),
                (Some(_), None) => return Some(core::cmp::Ordering::Greater),
                (Some(left_point), Some(right_point)) => {
                    // 已校验的 WTF-8 ⇒ 不该出现 `Err`；真出现就当"不可比"（不吞成相等 ✓）。
                    let left_point = left_point.ok()?;
                    let right_point = right_point.ok()?;
                    match left_point.cmp(&right_point) {
                        core::cmp::Ordering::Equal => {}
                        ordering => return Some(ordering),
                    }
                }
            }
        }
    }

#[inline]
    pub fn order_of(
        &self,
        left: NonNull<Header>,
        right: NonNull<Header>,
    ) -> Result<Option<core::cmp::Ordering>, ExecError> {
        self.order_of_at(left, right, 0)
    }

    /// 带**原生递归深度**的 `order_of`（序列字典序递归；A-0）。
    fn order_of_at(
        &self,
        left: NonNull<Header>,
        right: NonNull<Header>,
        depth: usize,
    ) -> Result<Option<core::cmp::Ordering>, ExecError> {
        if depth > self.recursion_limit() {
            return Err(crate::executor::native_recursion_error(self));
        }
        // **整数优先按整数比** ✓（第 632 轮真 bug 修 ✗）：先前一律转 `f64` ✗ ⇒ 大整数（`int_value`
        // 只认小整数 ✓ ⇒ 给 `None` ✗）落进"比不了" ✗ ⇒ `min(1 << 100, 5)` 报
        // `'<' not supported between instances of 'int' and 'int'` ✗（`Lib/re` 就断在这 ✓）；
        // 顺带也免掉"大整数转 f64 丢精度" ✗。用的是现成的 `IntValue::cmp` ✓（`bigint.rs:106` ✓）。
        let integer = |object: NonNull<Header>| -> Option<crate::bigint::IntValue> {
            let ty = self.type_of(object);
            if ty == self.singletons().bool_type()
                || self.is_subtype(ty, self.singletons().int_type())
            {
                return self.int_of(object);
            }
            None
        };
        if let (Some(left_integer), Some(right_integer)) = (integer(left), integer(right)) {
            return Ok(Some(left_integer.cmp(&right_integer)));
        }
        let number = |object: NonNull<Header>| -> Option<f64> {
            // SAFETY: object 是存活对象。
            let ty = unsafe { object.as_ref() }.ty();
            if let Some(value) = self.int_value(object) {
                if ty == self.singletons().bool_type() || ty == self.singletons().int_type() {
                    return Some(value as f64);
                }
            }
            if let Some(value) = self.float_value(object) {
                if ty == self.hot_type(HotId::Float)? {
                    return Some(value);
                }
            }
            None
        };
        if let (Some(left_number), Some(right_number)) = (number(left), number(right)) {
            return Ok(left_number.partial_cmp(&right_number));
        }
        // **序列字典序** ✓（task-23 ✓）：`tuple` 之间、`list` 之间（各自子类也算同族 ✓）逐元素比 ✓，
        // 首个不等元素定序（递归走本函数 ✓）、一方是前缀 ⇒ 短的更小 ✓。`sorted`／`list.sort` 走的
        // 就是这里 ✓（`Lib/heapq.py` 的 `nsmallest`／`nlargest` 立据 ✓）。**混合**（tuple vs list）
        // 与"元素比不了"都回 `None` ✓ ⇒ 由调用方报 `'<' not supported between instances of …` ✓。
        let left_is_tuple = self.tuple_items(left).is_some();
        let right_is_tuple = self.tuple_items(right).is_some();
        if left_is_tuple == right_is_tuple {
            let left_sequence = if left_is_tuple { self.tuple_items(left) } else { self.list_items(left) };
            let right_sequence = if right_is_tuple { self.tuple_items(right) } else { self.list_items(right) };
            if let (Some(left_items), Some(right_items)) = (left_sequence, right_sequence) {
                for (first, second) in left_items.iter().zip(right_items.iter()) {
                    if crate::executor::values_equal_public(self, *first, *second)? {
                        continue;
                    }
                    return self.order_of_at(*first, *second, depth + 1);
                }
                return Ok(Some(left_items.len().cmp(&right_items.len())));
            }
        }
        // **`str` 的码点序**（Task-66 ✓）：合法 UTF-8 走 `str::cmp`（字节序＝码点序 ⇒ 旧行为零变化 ✓），
        // 含孤立代理按码点逐位比（不再经 `value()` ⇒ 不 panic ✓）。
        if let Some(ordering) = self.str_order_cmp(left, right) {
            return Ok(Some(ordering));
        }
        // **富比较协议**（task-12 ✓）：内建快速路径都判不出时，照 `COMPARE_OP` 的**同一处真相**
        // （`executor::compare_public`：正向方法 → `NotImplemented` 走反向 → 再判不出报 `TypeError`）
        // 判 `<`／`>` —— `sorted`／`list.sort`／`heapq` 排**用户对象**要靠它 ✓（真 `unittest` 的
        // `functools.cmp_to_key` 把方法名包成 `KeyWrapper` 再 `sorted`，先前就撞在这条上 ✗）。
        // `compare_public` 报错（两边都没有可比方法）⇒ 仍回 `None`：调用方照旧报
        // `'<' not supported between instances of …` ✓（文案不变）。
        // **`<` 失败才认"比不了"**（round 114）：参照排序只问 `a < b` ✓ —— 两次都 `False`
        // **不是错误**（就是"不小于"，按相等处理 ✓）⇒ 先前再判 `==` ✗ ⇒ 没有 `__eq__` 的用户类
        //（`pprint` 的 `_safe_key` 就是！）被判"比不了" ✗（`test_pprint` 的 `compact_width`／
        // `set_of_sets_reprs` 报 `'<' not supported between instances of '_safe_key'` ✗）。
        // **P5a-pre**：`compare_public` 的 Err 有两种含义 —— ①"两边都没有可比方法"（它自己
        // 生成的那条 `TypeError: '<' not supported between instances of 'A' and 'B'`，语义上
        // 等于旧代码的 `Ok(None)`，由调用方报同文案）②**用户 dunder 抛出**的异常（必须原样
        // 上抛，参照如此）。这里用"**出错信息的类型名＋符号恰好等于 compare_public 生成的那条**"
        // 把 ① 认出来（② 的类型/文案不同 ⇒ 原样返回）；随后 ② 连 `RecursionError` 等也传播。
        match crate::executor::compare_public(self, left, right, "<", 0) {
            Ok(true) => return Ok(Some(core::cmp::Ordering::Less)),
            Ok(false) => match crate::executor::compare_public(self, left, right, ">", 0) {
                Ok(true) => return Ok(Some(core::cmp::Ordering::Greater)),
                Ok(false) => return Ok(Some(core::cmp::Ordering::Equal)),
                Err(error) => {
                    if !self.is_generated_unsupported_compare(&error, ">", left, right) {
                        return Err(error);
                    }
                    crate::executor::runtime::discard_error(self, &error);
                }
            },
            Err(error) => {
                if !self.is_generated_unsupported_compare(&error, "<", left, right) {
                    return Err(error);
                }
                crate::executor::runtime::discard_error(self, &error);
            }
        }
        Ok(None)
    }

    /// **P5a-pre**：这个 `compare_public` 的 `Err` 是不是它**自己生成**的
    /// `TypeError: '<symbol>' not supported between instances of 'A' and 'B'`？
    ///
    /// 是 ⇒ 语义是"两边都没有可比方法"（旧代码吞掉后回 `Ok(None)`，调用方会生成同一条
    /// `TypeError`）；不是 ⇒ 用户 dunder／宿主回调抛出的异常，必须原样传播。
    /// 用户抛的 `TypeError` 若**恰好**与生成文案一致会被误判——这是"不改 `protocol.rs`、
    /// 只在本侧最小分流"的已知边角（正常用户异常类型/文案不同，且下游测试覆盖 `KeyError`/
    /// `ValueError`/自定义异常）。
    fn is_generated_unsupported_compare(
        &self,
        error: &ExecError,
        symbol: &str,
        left: NonNull<Header>,
        right: NonNull<Header>,
    ) -> bool {
        let ExecError::Raised { exception } = error else {
            return false;
        };
        // SAFETY: 异常对象存活（RaiseRef 持有）。
        let object = unsafe { &*exception.get().as_ptr().cast::<crate::builtin_objects::ExceptionObject>() };
        let Some(first) = object.args().first().copied() else {
            return false;
        };
        let Some(text) = self.text_of(first) else {
            return false;
        };
        let expected = format!(
            "'{symbol}' not supported between instances of '{}' and '{}'",
            self.type_name(self.type_of(left)),
            self.type_name(self.type_of(right)),
        );
        text == expected
    }

    /// **只读实例字典**（JIT 的属性快路）：不创建字典、不查类型/描述符、不跑用户代码。
    ///
    /// 返回 `None` ＝ 这个对象没有实例字典（或类型不带 `HAS_INSTANCE_DICT`）；调用方按
    /// "属性不可快取" 回落。`Header::instance_dict()` 只覆盖 OM-14 的外挂字典；内联
    /// `AttributeObject`／类型对象命名空间由这里统一处理（与执行器同一处真相）。
    pub fn instance_attributes_of(&self, object: NonNull<Header>) -> Option<NonNull<Header>> {
        crate::executor::protocol::instance_attributes(self, object)
    }

    /// **取属性（可选）**（第 148 轮）：直接复用执行器那条属性通道 ✓（**一处真相** ✓）——
    /// 内建 `getattr`／`hasattr` 要的就是它 ✓。**必须走它** ✗：早先我直接拿对象当 `dict` 查
    /// （`dict_get` ✗ 会把指针强转成 `DictObject` 读 ⇒ **UB** ✓，实测触发 abort ✓）。
    pub fn attribute_optional_of(
        &self,
        object: NonNull<Header>,
        name: &str,
    ) -> Result<Option<NonNull<Header>>, ExecError> {
        crate::executor::attribute::attribute_optional(self, object, name)
    }

    /// **可选属性探针（探测失败即当"没有"）**：探针抛出的异常**当场丢弃并归还引用** ✓。
    ///
    /// 动因（round 256 真泄漏修 ✗；round 77／170 同族）：先前大量站点写
    /// `attribute_optional_of(...).ok().flatten()` ✗ —— `Err(Raised)` 那份异常引用被丢掉
    /// ⇒ 每探一次漏一颗（其回溯链再钉住整帧；`test_weakref` 的 live 增长/超时由此累积）。
    /// **一处真相**：需要"可选"语义都走这里，不再手写 `.ok()` ✓。
    pub fn attribute_optional_discarding(
        &self,
        object: NonNull<Header>,
        name: &str,
    ) -> Option<NonNull<Header>> {
        match self.attribute_optional_of(object, name) {
            Ok(found) => found,
            Err(error) => {
                crate::executor::runtime::discard_error(self, &error);
                None
            }
        }
    }
}

/// **`cp437` 表**（第 726 轮 ✓）：由参照本机 `bytes(range(256)).decode('cp437')` 生成 ✓
///（`Lib/zipfile` 用它解文件名 ✓；`encodings/cp437.py` 那条路要 namedtuple，见「未修 bug」✓）。
pub(crate) const CP437: [char; 256] = ['\u{0}', '\u{1}', '\u{2}', '\u{3}', '\u{4}', '\u{5}', '\u{6}', '\u{7}', '\u{8}', '\u{9}', '\u{a}', '\u{b}', '\u{c}', '\u{d}', '\u{e}', '\u{f}', '\u{10}', '\u{11}', '\u{12}', '\u{13}', '\u{14}', '\u{15}', '\u{16}', '\u{17}', '\u{18}', '\u{19}', '\u{1a}', '\u{1b}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{1f}', '\u{20}', '\u{21}', '\u{22}', '\u{23}', '\u{24}', '\u{25}', '\u{26}', '\u{27}', '\u{28}', '\u{29}', '\u{2a}', '\u{2b}', '\u{2c}', '\u{2d}', '\u{2e}', '\u{2f}', '\u{30}', '\u{31}', '\u{32}', '\u{33}', '\u{34}', '\u{35}', '\u{36}', '\u{37}', '\u{38}', '\u{39}', '\u{3a}', '\u{3b}', '\u{3c}', '\u{3d}', '\u{3e}', '\u{3f}', '\u{40}', '\u{41}', '\u{42}', '\u{43}', '\u{44}', '\u{45}', '\u{46}', '\u{47}', '\u{48}', '\u{49}', '\u{4a}', '\u{4b}', '\u{4c}', '\u{4d}', '\u{4e}', '\u{4f}', '\u{50}', '\u{51}', '\u{52}', '\u{53}', '\u{54}', '\u{55}', '\u{56}', '\u{57}', '\u{58}', '\u{59}', '\u{5a}', '\u{5b}', '\u{5c}', '\u{5d}', '\u{5e}', '\u{5f}', '\u{60}', '\u{61}', '\u{62}', '\u{63}', '\u{64}', '\u{65}', '\u{66}', '\u{67}', '\u{68}', '\u{69}', '\u{6a}', '\u{6b}', '\u{6c}', '\u{6d}', '\u{6e}', '\u{6f}', '\u{70}', '\u{71}', '\u{72}', '\u{73}', '\u{74}', '\u{75}', '\u{76}', '\u{77}', '\u{78}', '\u{79}', '\u{7a}', '\u{7b}', '\u{7c}', '\u{7d}', '\u{7e}', '\u{7f}', '\u{c7}', '\u{fc}', '\u{e9}', '\u{e2}', '\u{e4}', '\u{e0}', '\u{e5}', '\u{e7}', '\u{ea}', '\u{eb}', '\u{e8}', '\u{ef}', '\u{ee}', '\u{ec}', '\u{c4}', '\u{c5}', '\u{c9}', '\u{e6}', '\u{c6}', '\u{f4}', '\u{f6}', '\u{f2}', '\u{fb}', '\u{f9}', '\u{ff}', '\u{d6}', '\u{dc}', '\u{a2}', '\u{a3}', '\u{a5}', '\u{20a7}', '\u{192}', '\u{e1}', '\u{ed}', '\u{f3}', '\u{fa}', '\u{f1}', '\u{d1}', '\u{aa}', '\u{ba}', '\u{bf}', '\u{2310}', '\u{ac}', '\u{bd}', '\u{bc}', '\u{a1}', '\u{ab}', '\u{bb}', '\u{2591}', '\u{2592}', '\u{2593}', '\u{2502}', '\u{2524}', '\u{2561}', '\u{2562}', '\u{2556}', '\u{2555}', '\u{2563}', '\u{2551}', '\u{2557}', '\u{255d}', '\u{255c}', '\u{255b}', '\u{2510}', '\u{2514}', '\u{2534}', '\u{252c}', '\u{251c}', '\u{2500}', '\u{253c}', '\u{255e}', '\u{255f}', '\u{255a}', '\u{2554}', '\u{2569}', '\u{2566}', '\u{2560}', '\u{2550}', '\u{256c}', '\u{2567}', '\u{2568}', '\u{2564}', '\u{2565}', '\u{2559}', '\u{2558}', '\u{2552}', '\u{2553}', '\u{256b}', '\u{256a}', '\u{2518}', '\u{250c}', '\u{2588}', '\u{2584}', '\u{258c}', '\u{2590}', '\u{2580}', '\u{3b1}', '\u{df}', '\u{393}', '\u{3c0}', '\u{3a3}', '\u{3c3}', '\u{b5}', '\u{3c4}', '\u{3a6}', '\u{398}', '\u{3a9}', '\u{3b4}', '\u{221e}', '\u{3c6}', '\u{3b5}', '\u{2229}', '\u{2261}', '\u{b1}', '\u{2265}', '\u{2264}', '\u{2320}', '\u{2321}', '\u{f7}', '\u{2248}', '\u{b0}', '\u{2219}', '\u{b7}', '\u{221a}', '\u{207f}', '\u{b2}', '\u{25a0}', '\u{a0}'];

/// **内置快速路径的编码名归一**（`utf-8`／`ascii`／`latin-1`／`cp437` 四档 —— **一处真相** ✓）。
///
/// 两个旧实现各有一张白名单（`str.encode` 在 `builtin/str.rs`、`bytes.decode` 在这份文件 ✗）——
/// task-9 把它们合到这里：内置四档走**快路径**（下面的 `encode_builtin`／`decode_builtin`），
/// **其余一律委派** `_codecs.lookup`（见 [`Instance::encode_with_encoding_and_errors`]）。
///
/// 别名取参照 `_codecs.lookup` 与两张旧表的**并集**；不在表里的名字交给注册表（`encodings`
/// 一族的别名更全，例如 `us`／`cp65001` 之外的 `ansi_x3.4_1986` 等 ✓）。
pub(crate) fn builtin_encoding(name: &str) -> Option<&'static str> {
    let lowered = name.to_ascii_lowercase().replace(['_', ' '], "-");
    match lowered.as_str() {
        "utf-8" | "utf8" | "u8" | "utf" | "cp65001" => Some("utf-8"),
        "ascii" | "us-ascii" | "646" | "ansi-x3.4-1968" => Some("ascii"),
        "latin-1" | "latin1" | "latin" | "iso-8859-1" | "iso8859-1" | "8859" | "cp819" | "l1" => {
            Some("latin-1")
        }
        "cp437" | "437" | "ibm437" | "csibm437" => Some("cp437"),
        _ => None,
    }
}

/// 错误处理器名字的分型（内置四档的**错误**路径，照参照）：
/// `strict`／`ignore`／`replace` 在调用处各接一条；其余名字——参照的内建三条未接线的报
/// `NotImplementedError`（如实，不伪造输出），**没注册过的**照参照报 `LookupError` ✓。
fn builtin_error_handler_failure(instance: &Instance, codec: &str, handler: &str) -> ExecError {
    if matches!(handler, "xmlcharrefreplace" | "backslashreplace" | "namereplace") {
        instance.raise_builtin_error(
            "NotImplementedError",
            &format!(
                "`{codec}` codec 的 `{handler}` 错误处理器尚未接线（只认 strict／ignore／replace）"
            ),
        )
    } else {
        instance.raise_builtin_error(
            "LookupError",
            &format!("unknown error handler name '{handler}'"),
        )
    }
}

/// 字符字面量（照参照的转义形态 ✓）：≤ `0xFF` 用 `\xNN`、BMP 用 `\uNNNN`、增补面用 `\UNNNNNNNN`。
fn character_literal(codepoint: u32) -> String {
    if codepoint <= 0xFF {
        format!("\\x{codepoint:02x}")
    } else if codepoint <= 0xFFFF {
        format!("\\u{codepoint:04x}")
    } else {
        format!("\\U{codepoint:08x}")
    }
}

/// **WTF-8 文本的码点表**（`str` 的载荷由 S2 校验过 ⇒ 这里必成功）。
fn code_points_of(text: &[u8]) -> Vec<u32> {
    crate::wtf8::code_points(text)
        .map(|point| point.expect("str 载荷必须是合法 WTF-8"))
        .collect()
}

/// 一串**连续代理**的 `UnicodeEncodeError`（UTF-8 编码器口径，实测 3.14.4）：
/// - 单个 ⇒ `can't encode character '\ud800' in position N: surrogates not allowed`；
/// - 连续多个 ⇒ `can't encode characters in position N-M: surrogates not allowed` ✓。
fn surrogate_encode_error(
    instance: &Instance,
    points: &[u32],
    start: usize,
    escapable: Option<(u32, u32)>,
) -> ExecError {
    let mut end = start + 1;
    while end < points.len() && crate::wtf8::is_surrogate(points[end]) {
        if let Some((low, high)) = escapable {
            if (low..=high).contains(&points[end]) {
                break;
            }
        }
        end += 1;
    }
    let last = end - 1;
    let message = if last == start {
        format!(
            "'utf-8' codec can't encode character '{}' in position {start}: surrogates not allowed",
            character_literal(points[start])
        )
    } else {
        format!(
            "'utf-8' codec can't encode characters in position {start}-{last}: surrogates not allowed"
        )
    };
    instance.raise_builtin_error("UnicodeEncodeError", &message)
}

/// **UTF-8 编码器**（P3-38 S3a）：`surrogateescape` 只把 `U+DC80..=U+DCFF` 还原成单字节；
/// `surrogatepass` 把代理按 3 字节 UTF-8 写；其余处理器按参照的 `surrogates not allowed`／
/// `ignore`（跳过）／`replace`（`?`）走 ✓。
fn encode_utf8_builtin(
    instance: &Instance,
    text: &[u8],
    errors: &str,
) -> Result<Vec<u8>, ExecError> {
    let points = code_points_of(text);
    let mut out: Vec<u8> = Vec::with_capacity(text.len());
    let mut position = 0usize;
    while position < points.len() {
        let code = points[position];
        if crate::wtf8::is_surrogate(code) {
            match errors {
                "surrogatepass" => {
                    crate::wtf8::encode_code_point(code, &mut out)
                        .expect("代理 U+D800..U+DFFF 在 WTF-8 范围内");
                }
                "surrogateescape" if (0xDC80..=0xDCFF).contains(&code) => {
                    out.push((code - 0xDC00) as u8);
                }
                "ignore" => {}
                "replace" => out.push(b'?'),
                // **`backslashreplace`** ✓（round 49）：代理码点写成 `\uD800` 形式（参照 ✓）。
                "backslashreplace" => out.extend(character_literal(code).bytes()),
                "strict" => return Err(surrogate_encode_error(instance, &points, position, None)),
                "surrogateescape" => {
                    return Err(surrogate_encode_error(
                        instance,
                        &points,
                        position,
                        Some((0xDC80, 0xDCFF)),
                    ))
                }
                other => return Err(builtin_error_handler_failure(instance, "utf-8", other)),
            }
        } else {
            crate::wtf8::encode_code_point(code, &mut out)
                .expect("合法码点必可编码");
        }
        position += 1;
    }
    Ok(out)
}

/// **`ascii` 编码**：`surrogateescape` 只救 `U+DC80..=U+DCFF`；其余不可编码字符按
/// `ordinal not in range(128)`（`surrogatepass` 对非 UTF-8 编解码器等同 strict ✓）。
fn encode_ascii_builtin(
    instance: &Instance,
    text: &[u8],
    errors: &str,
) -> Result<Vec<u8>, ExecError> {
    let mut out: Vec<u8> = Vec::with_capacity(text.len());
    for (position, code) in code_points_of(text).into_iter().enumerate() {
        if code < 0x80 {
            out.push(code as u8);
            continue;
        }
        if errors == "surrogateescape" && (0xDC80..=0xDCFF).contains(&code) {
            out.push((code - 0xDC00) as u8);
            continue;
        }
        match errors {
            "ignore" => {}
            "replace" => out.push(b'?'),
            // **`backslashreplace`** ✓（round 49）：不可编码字符 ⇒ `\xNN`／`\uNNNN`／`\UNNNNNNNN`
            // 文本形式（小写十六进制，照参照 ✓）。`Lib/doctest.py` 的 `ascii()` 一族走它 ✓。
            "backslashreplace" => out.extend(character_literal(code).bytes()),
            // `surrogateescape` 对**不可逃逸**的字符（含 U+D800..DC7F／DD00..DFFF 与普通
            // 不可编码字符）照参照回本编解码器的 strict 文案 ✓（只有 UTF-8 才说 surrogates not allowed）。
            "strict" | "surrogatepass" | "surrogateescape" => {
                return Err(instance.raise_builtin_error(
                    "UnicodeEncodeError",
                    &format!(
                        "'ascii' codec can't encode character '{}' in position {position}: ordinal not in range(128)",
                        character_literal(code)
                    ),
                ))
            }
            other => return Err(builtin_error_handler_failure(instance, "ascii", other)),
        }
    }
    Ok(out)
}

/// **`latin-1` 编码**：`surrogateescape` 同上（只救 `U+DC80..=U+DCFF`）。
fn encode_latin1_builtin(
    instance: &Instance,
    text: &[u8],
    errors: &str,
) -> Result<Vec<u8>, ExecError> {
    let mut out: Vec<u8> = Vec::with_capacity(text.len());
    for (position, code) in code_points_of(text).into_iter().enumerate() {
        if code <= 0xFF {
            out.push(code as u8);
            continue;
        }
        if errors == "surrogateescape" && (0xDC80..=0xDCFF).contains(&code) {
            out.push((code - 0xDC00) as u8);
            continue;
        }
        match errors {
            "ignore" => {}
            "replace" => out.push(b'?'),
            // **`backslashreplace`** ✓（round 49，同 ascii 口径）。
            "backslashreplace" => out.extend(character_literal(code).bytes()),
            "strict" | "surrogatepass" | "surrogateescape" => {
                return Err(instance.raise_builtin_error(
                    "UnicodeEncodeError",
                    &format!(
                        "'latin-1' codec can't encode character '{}' in position {position}: ordinal not in range(256)",
                        character_literal(code)
                    ),
                ))
            }
            other => return Err(builtin_error_handler_failure(instance, "latin-1", other)),
        }
    }
    Ok(out)
}

/// **`cp437` 编码**（`charmap` 口径：文案用 `'charmap' codec … character maps to <undefined>`）。
fn encode_cp437_builtin(
    instance: &Instance,
    text: &[u8],
    errors: &str,
) -> Result<Vec<u8>, ExecError> {
    let table = crate::instance::CP437;
    let mut out: Vec<u8> = Vec::with_capacity(text.len());
    for (position, code) in code_points_of(text).into_iter().enumerate() {
        if let Some(byte) = table.iter().position(|candidate| *candidate as u32 == code) {
            out.push(byte as u8);
            continue;
        }
        if errors == "surrogateescape" && (0xDC80..=0xDCFF).contains(&code) {
            out.push((code - 0xDC00) as u8);
            continue;
        }
        match errors {
            "ignore" => {}
            "replace" => out.push(b'?'),
            // **`backslashreplace`** ✓（round 49，同 ascii 口径）。
            "backslashreplace" => out.extend(character_literal(code).bytes()),
            "strict" | "surrogatepass" | "surrogateescape" => {
                return Err(instance.raise_builtin_error(
                    "UnicodeEncodeError",
                    &format!(
                        "'charmap' codec can't encode character '\\u{:04x}' in position {position}: character maps to <undefined>",
                        code
                    ),
                ))
            }
            other => return Err(builtin_error_handler_failure(instance, "cp437", other)),
        }
    }
    Ok(out)
}

/// **内置四档的编码快路径**（P3-38 S3a：输入是 **WTF-8 字节**，返回编码字节）。
fn encode_builtin(
    instance: &Instance,
    text: &[u8],
    codec: &'static str,
    errors: &str,
) -> Result<Vec<u8>, ExecError> {
    match codec {
        "utf-8" => encode_utf8_builtin(instance, text, errors),
        "latin-1" => encode_latin1_builtin(instance, text, errors),
        "ascii" => encode_ascii_builtin(instance, text, errors),
        "cp437" => encode_cp437_builtin(instance, text, errors),
        _ => unreachable!("builtin_encoding 只回四档"),
    }
}

/// UTF-8 解码错误的文案（照参照的分型：`invalid start byte`／`invalid continuation byte`／
/// `unexpected end of data`；单字节用 `byte 0x.. in position N`、多字节用 `bytes in position N-M` ✓）。
fn utf8_decode_error(instance: &Instance, value: &[u8], start: usize, error_len: Option<usize>) -> ExecError {
    let byte = value.get(start).copied().unwrap_or(0);
    let (reason, end) = match error_len {
        None => ("unexpected end of data", value.len()),
        Some(length) => {
            // 起始字节合法（0xC2..=0xF4）但续字节非法 ⇒ continuation；否则 start
            let reason = if (0xC2..=0xF4).contains(&byte) {
                "invalid continuation byte"
            } else {
                "invalid start byte"
            };
            (reason, (start + length).min(value.len()))
        }
    };
    let message = if end.saturating_sub(start) == 1 {
        format!("'utf-8' codec can't decode byte 0x{byte:02x} in position {start}: {reason}")
    } else {
        format!(
            "'utf-8' codec can't decode bytes in position {start}-{}: {reason}",
            end.saturating_sub(1)
        )
    };
    instance.raise_builtin_error("UnicodeDecodeError", &message)
}

/// **WTF-8 字节 ⇒ str 载荷**（解码结果交给 `new_str_wtf8`；结果必是合法 WTF-8 ✓）。
fn bytes_as_str(instance: &Instance, bytes: &[u8]) -> NonNull<Header> {
    instance
        .new_str_wtf8(bytes)
        .expect("解码产物必须是合法 WTF-8")
}

/// **UTF-8 解码**（P3-38 S3a）：返回 **WTF-8 字节**与**消耗的字节数**。
///
/// 处理器口径（照参照 3.14.4 实测）：
/// - `surrogateescape`：**逐字节**把不可解码字节映射成 `U+DC00+byte`（`ED A0 80` ⇒
///   `\udced\udca0\udc80`，`C3` 截断 ⇒ `\udcc3`）✓；
/// - `surrogatepass`：只接**合法的 3 字节代理序列**（`ED A0..BF 80..BF`）；其余非法照 strict 报 ✓；
/// - `ignore`／`replace`：**逐字节**跳过／替换（`ED A0 80` ⇒ 3 个 `U+FFFD` ✓）；
/// - `final=false` 时**末尾截断**序列**留着**（返回已解部分与消耗数；`_codecs.utf_8_decode` 用）✓。
fn decode_utf8_builtin(
    instance: &Instance,
    value: &[u8],
    errors: &str,
    final_round: bool,
) -> Result<(Vec<u8>, usize), ExecError> {
    let mut out: Vec<u8> = Vec::with_capacity(value.len());
    let mut position = 0usize;
    while position < value.len() {
        match core::str::from_utf8(&value[position..]) {
            Ok(rest) => {
                out.extend_from_slice(rest.as_bytes());
                return Ok((out, value.len()));
            }
            Err(error) => {
                let valid = error.valid_up_to();
                if valid > 0 {
                    out.extend_from_slice(&value[position..position + valid]);
                    position += valid;
                    continue;
                }
                // `surrogatepass`：3 字节代理序列（WTF-8 的 ED A0..BF 80..BF）解成代理码点 ✓。
                if errors == "surrogatepass"
                    && value[position] == 0xED
                    && position + 2 < value.len()
                    && (0xA0..=0xBF).contains(&value[position + 1])
                    && (0x80..=0xBF).contains(&value[position + 2])
                {
                    let code = 0xD800
                        | (((u32::from(value[position + 1]) & 0x3F) << 6)
                            | (u32::from(value[position + 2]) & 0x3F));
                    crate::wtf8::encode_code_point(code, &mut out)
                        .expect("代理码点在 WTF-8 范围内");
                    position += 3;
                    continue;
                }
                let error_len = error.error_len();
                if error_len.is_none() && !final_round {
                    // 末尾截断：留给下一段（与 strict 无关 —— 参照的增量口径 ✓）。
                    return Ok((out, position));
                }
                // **错误单元的字节跨度**（照参照 3.14.4 实测）：
                // - 结构错（`Some(n)`）⇒ 一次跨 `n` 字节（`replace` 只吐**一个** U+FFFD、
                //   `ignore` 一次跳过这 n 字节 —— `b'\xe2\x82('` 的 replace ⇒ `'�('` ✓）；
                // - 末尾截断（`None`）⇒ 整段剩余前缀算**一个**错误单元（`b'ab\xe3\x81'` ⇒ `'ab�'` ✓，
                //   不是逐字节吐两个 ✗）。
                // `surrogateescape` 例外：**跨度内逐字节**映射 U+DC00+byte ✓
                //（`b'\xe2\x82('` ⇒ `'\udce2\udc82('` ✓）。
                let span = error_len.unwrap_or(value.len() - position);
                match errors {
                    "strict" | "surrogatepass" => {
                        return Err(utf8_decode_error(instance, value, position, error_len))
                    }
                    "ignore" => position += span,
                    "replace" => {
                        crate::wtf8::encode_code_point(0xFFFD, &mut out)
                            .expect("U+FFFD 可编码");
                        position += span;
                    }
                    "surrogateescape" => {
                        for byte in &value[position..position + span] {
                            crate::wtf8::encode_code_point(0xDC00 + u32::from(*byte), &mut out)
                                .expect("U+DC80..U+DCFF 在 WTF-8 范围内");
                        }
                        position += span;
                    }
                    other => return Err(builtin_error_handler_failure(instance, "utf-8", other)),
                }
            }
        }
    }
    Ok((out, value.len()))
}

/// **`ascii` 解码**（`surrogateescape`：非法单字节 ⇒ `U+DC00+byte`；`surrogatepass` 等同 strict ✓）。
fn decode_ascii_builtin(
    instance: &Instance,
    value: &[u8],
    errors: &str,
) -> Result<Vec<u8>, ExecError> {
    let mut out: Vec<u8> = Vec::with_capacity(value.len());
    for (position, byte) in value.iter().enumerate() {
        if *byte < 0x80 {
            out.push(*byte);
            continue;
        }
        match errors {
            "ignore" => {}
            "replace" => {
                crate::wtf8::encode_code_point(0xFFFD, &mut out).expect("U+FFFD 可编码");
            }
            "surrogateescape" => {
                crate::wtf8::encode_code_point(0xDC00 + u32::from(*byte), &mut out)
                    .expect("U+DC80..U+DCFF 在 WTF-8 范围内");
            }
            "strict" | "surrogatepass" => {
                return Err(instance.raise_builtin_error(
                    "UnicodeDecodeError",
                    &format!(
                        "'ascii' codec can't decode byte 0x{byte:02x} in position {position}: ordinal not in range(128)"
                    ),
                ))
            }
            other => return Err(builtin_error_handler_failure(instance, "ascii", other)),
        }
    }
    Ok(out)
}

/// **`latin-1` 解码**（不可能失败）。
fn decode_latin1_builtin(value: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(value.len());
    for byte in value {
        crate::wtf8::encode_code_point(u32::from(*byte), &mut out).expect("latin-1 码点可编码");
    }
    out
}

/// **`cp437` 解码**（不可能失败）。
fn decode_cp437_builtin(value: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(value.len());
    for byte in value {
        let character = crate::instance::CP437[*byte as usize];
        crate::wtf8::encode_code_point(character as u32, &mut out)
            .expect("cp437 码点可编码");
    }
    out
}

/// **内置四档的解码快路径**（P3-38 S3a：返回 **WTF-8 字节**）。
fn decode_builtin(
    instance: &Instance,
    value: &[u8],
    codec: &'static str,
    errors: &str,
) -> Result<Vec<u8>, ExecError> {
    match codec {
        "utf-8" => decode_utf8_builtin(instance, value, errors, true).map(|(bytes, _)| bytes),
        "ascii" => decode_ascii_builtin(instance, value, errors),
        "latin-1" => Ok(decode_latin1_builtin(value)),
        "cp437" => Ok(decode_cp437_builtin(value)),
        _ => unreachable!("builtin_encoding 只回四档"),
    }
}

impl Instance {
    /// 调 `_codecs.lookup(encoding)`（**一处委派**：内置四档之外的名字全走它 ✓）。
    ///
    /// `_codecs.lookup` 自己会（①）查内建表、（②）问已注册的 search function、（③）**懒导入**
    /// `encodings` 再问 —— 因此这里不需要知道任何编码清单 ✓（白名单只有 [`builtin_encoding`] 一张）。
    fn codec_registry_lookup(&self, encoding: &str) -> Result<NonNull<Header>, ExecError> {
        let unavailable = || {
            self.raise_builtin_error("LookupError", &format!("unknown encoding: {encoding}"))
        };
        let Some(modules) = self.modules() else {
            return Err(unavailable());
        };
        let Some(module) = self.dict_get(modules, "_codecs") else {
            return Err(unavailable());
        };
        let Some(namespace) = crate::executor::protocol::mounted_instance_dict(self, module) else {
            return Err(unavailable());
        };
        let Some(lookup) = self.dict_get(namespace, "lookup") else {
            return Err(unavailable());
        };
        let name = self.new_str(encoding);
        let result = crate::executor::call::call_value(self, lookup, &[name], &[]);
        // SAFETY: `name` 是本函数刚拿到的**新引用** ✓。
        unsafe { self.release_object(name.as_ptr()) };
        result
    }

    /// 编码器返回值归一：注册表里的编解码器照参照交 `(bytes, 消耗数)` 二元组；本层的内建四档
    /// `CodecInfo` 交裸 `bytes` ⇒ 两种形态都认 ✓（返回**新引用**）。
    fn codec_output_value(&self, output: NonNull<Header>) -> Result<NonNull<Header>, ExecError> {
        let Some(items) = self.tuple_items(output) else {
            return Ok(output);
        };
        let Some(first) = items.first().copied() else {
            return Ok(output);
        };
        let retained = self.retain(first);
        // SAFETY: `output` 是调用方交来的**新引用** ⇒ 取完第一项就还掉 ✓。
        unsafe { self.release_object(output.as_ptr()) };
        Ok(retained)
    }

    /// 这个 `CodecInfo` 是不是**文本编码器**（`_is_text_encoding`；缺省 `True` ✓）。
    ///
    /// `rot13`／`base64` 一类是"任意对象编解码器"，`str.encode`／`bytes.decode` 碰到它们照参照报
    /// `LookupError: 'x' is not a text encoding; use codecs.encode() to handle arbitrary codecs` ✓
    /// （**不是** `TypeError`，实测 ✓；名字用**调用方给的原文**，`'ROT13'` 就报 `'ROT13'` ✓）。
    fn codec_is_text_encoding(&self, info: NonNull<Header>) -> Result<bool, ExecError> {
        let Some(flag) = self.attribute_optional_of(info, "_is_text_encoding")? else {
            return Ok(true);
        };
        self.truthiness_of(flag)
    }

    /// **委派编码**：`_codecs.lookup(encoding).encode(text, errors)`（返回 bytes）。
    fn delegate_encode(
        &self,
        text: &[u8],
        encoding: &str,
        errors: &str,
    ) -> Result<NonNull<Header>, ExecError> {
        let info = self.codec_registry_lookup(encoding)?;
        if !self.codec_is_text_encoding(info)? {
            return Err(self.raise_builtin_error(
                "LookupError",
                &format!(
                    "'{encoding}' is not a text encoding; use codecs.encode() to handle arbitrary codecs"
                ),
            ));
        }
        let Some(method) = self.attribute_optional_of(info, "encode")? else {
            return Err(self.raise_builtin_error(
                "LookupError",
                &format!("unknown encoding: {encoding}"),
            ));
        };
        let text_value = self
            .new_str_wtf8(text)
            .expect("`str.encode` 的载荷必须是合法 WTF-8");
        let errors_value = self.new_str(errors);
        let result = crate::executor::call::call_value(self, method, &[text_value, errors_value], &[]);
        // SAFETY: 两个实参是本函数的**新引用**（`call_value` 自己也 retain 过一份）⇒ 用完归还 ✓。
        unsafe {
            self.release_object(text_value.as_ptr());
            self.release_object(errors_value.as_ptr());
        }
        self.codec_output_value(result?)
    }

    /// **委派解码**：`_codecs.lookup(encoding).decode(bytes, errors)`（返回 str）。
    fn delegate_decode(
        &self,
        value: &[u8],
        encoding: &str,
        errors: &str,
    ) -> Result<NonNull<Header>, ExecError> {
        let info = self.codec_registry_lookup(encoding)?;
        if !self.codec_is_text_encoding(info)? {
            return Err(self.raise_builtin_error(
                "LookupError",
                &format!(
                    "'{encoding}' is not a text encoding; use codecs.decode() to handle arbitrary codecs"
                ),
            ));
        }
        let Some(method) = self.attribute_optional_of(info, "decode")? else {
            return Err(self.raise_builtin_error(
                "LookupError",
                &format!("unknown encoding: {encoding}"),
            ));
        };
        let bytes_value = self.new_bytes(value);
        let errors_value = self.new_str(errors);
        let result = crate::executor::call::call_value(self, method, &[bytes_value, errors_value], &[]);
        // SAFETY: 同上 —— 两个实参是本函数的新引用 ✓。
        unsafe {
            self.release_object(bytes_value.as_ptr());
            self.release_object(errors_value.as_ptr());
        }
        self.codec_output_value(result?)
    }

    /// **按名字解字节** ✓（`bytes.decode`／`str(bytes, …)`／`_io` 的**一处真相** ✓）：
    /// 内置四档走快路径，其余**委派 `_codecs.lookup` 注册表**（⇒ `Lib/encodings/*` 全族可用 ✓）。
    pub fn decode_with_encoding(
        &self,
        value: &[u8],
        encoding: &str,
    ) -> Result<NonNull<Header>, ExecError> {
        self.decode_with_encoding_and_errors(value, encoding, "strict")
    }

    /// [`Self::decode_with_encoding`] ＋ `errors`（P3-38 S3a：返回 **WTF-8 表示**的 `str` ✓）。
    pub fn decode_with_encoding_and_errors(
        &self,
        value: &[u8],
        encoding: &str,
        errors: &str,
    ) -> Result<NonNull<Header>, ExecError> {
        if let Some(codec) = builtin_encoding(encoding) {
            let bytes = decode_builtin(self, value, codec, errors)?;
            return Ok(bytes_as_str(self, &bytes));
        }
        self.delegate_decode(value, encoding, errors)
    }

    /// **按名字编文本** ✓（`str.encode`／`_io` 的**一处真相** ✓）：内置四档走快路径，
    /// 其余委派 `_codecs.lookup` 注册表（返回 **bytes** ✓）。
    ///
    /// **P3-38 S3a**：这是**合法 UTF-8 输入**的便利入口（`_io` 用）；含代理的输入走
    /// [`Self::encode_wtf8_with_encoding_and_errors`] ✓。
    pub fn encode_with_encoding(
        &self,
        text: &str,
        encoding: &str,
    ) -> Result<NonNull<Header>, ExecError> {
        self.encode_wtf8_with_encoding_and_errors(text.as_bytes(), encoding, "strict")
    }

    /// [`Self::encode_with_encoding`] ＋ `errors`（合法 UTF-8 输入便利入口）。
    pub fn encode_with_encoding_and_errors(
        &self,
        text: &str,
        encoding: &str,
        errors: &str,
    ) -> Result<NonNull<Header>, ExecError> {
        self.encode_wtf8_with_encoding_and_errors(text.as_bytes(), encoding, errors)
    }

    /// **按名字编码 WTF-8 字节**（P3-38 S3a；`str.encode` 走这条 ⇒ 输入可含孤立代理 ✓）。
    pub fn encode_wtf8_with_encoding_and_errors(
        &self,
        text: &[u8],
        encoding: &str,
        errors: &str,
    ) -> Result<NonNull<Header>, ExecError> {
        if let Some(codec) = builtin_encoding(encoding) {
            let bytes = encode_builtin(self, text, codec, errors)?;
            return Ok(self.new_bytes(&bytes));
        }
        self.delegate_encode(text, encoding, errors)
    }

    /// **内置四档的字节级解码**（P3-38 S3a；给 `_codecs` 模块用）：返回 **WTF-8 字节** ✓。
    pub fn decode_with_builtin_codec(
        &self,
        value: &[u8],
        codec: &str,
        errors: &str,
    ) -> Result<Vec<u8>, ExecError> {
        let Some(codec) = builtin_encoding(codec) else {
            return Err(self.raise_builtin_error(
                "LookupError",
                &format!("unknown encoding: {codec}"),
            ));
        };
        decode_builtin(self, value, codec, errors)
    }

    /// **内置四档的字节级编码**（P3-38 S3a；给 `_codecs` 模块用；输入是 **WTF-8 字节**）✓。
    pub fn encode_with_builtin_codec(
        &self,
        text: &[u8],
        codec: &str,
        errors: &str,
    ) -> Result<Vec<u8>, ExecError> {
        let Some(codec) = builtin_encoding(codec) else {
            return Err(self.raise_builtin_error(
                "LookupError",
                &format!("unknown encoding: {codec}"),
            ));
        };
        encode_builtin(self, text, codec, errors)
    }

    /// **UTF-8 单档增量解码**（P3-38 S3a；`_codecs.utf_8_decode` 用）：
    /// 返回 `(WTF-8 字节, 消耗字节数)` ✓；`final_round=false` 时末尾截断序列**留着** ✓。
    pub fn decode_utf8_with_errors(
        &self,
        value: &[u8],
        errors: &str,
        final_round: bool,
    ) -> Result<(Vec<u8>, usize), ExecError> {
        decode_utf8_builtin(self, value, errors, final_round)
    }
}
