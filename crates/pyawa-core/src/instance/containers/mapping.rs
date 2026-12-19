// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Instance {
    pub fn dict_set(&self, mapping: NonNull<Header>, key: &str, value: NonNull<Header>) {
        self.zombie_probe(mapping);
        // **借用 ⇒ 自己加一份** ✓（`OM-` 口径统一 ✓）。
        unsafe { self.incref_object(value.as_ptr()) };
        // **接管前的"欠计数"检测** ✓（第 275 轮，`PYAWA_DANGLING=1`）：`dict_set` **接管**一份引用 ✓
        // ⇒ 交来的值若**引用计数已是 0** ✗ ⇒ 调用方给的是**借来的**（或已死的）那份 ✓ ⇒ 字典从此持有一份
        // **不存在的**引用 ✓ ⇒ 迟早悬垂 ✓。报出**键名** ✓ ⇒ 一次把这类站点逐个点出来 ✓。
        if dangling_mode() {
            let header = unsafe { value.as_ref() };
            if !header.is_immortal() && header.refcount() == 0 {
                panic!("[欠计数] dict_set(`{key}`) 接管的值**计数已是 0** ✗ ⇒ 调用方交的是**借来的**引用 ✓");
            }
        }
        // **按哈希索引查**（`P3-41` round 42）：`hash_text(key)` 与 `key_hash` 同族 ⇒ 命中直接
        // `replace_value`（**保住插入顺序** ✓，参照也如此；先前 remove 再 insert 会把键挪到末尾 ✗）。
        let hash = crate::executor::values::hash_text(key);
        if let Some(position) = self.dict_lookup_hashed(mapping, hash, |existing| {
            self.text_of(existing) == Some(key)
        }) {
            // SAFETY: 调用方保证 mapping 是本实例里存活的 dict。
            let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
            let old_value = dict.replace_value(position, value).expect("position 刚由索引给出");
            // **同值重存 ＋ 计数只有 1** ✗（第 275 轮）：替换前要判"新值是不是就是旧值" ✓。
            if dangling_mode() && old_value.as_ptr() == value.as_ptr() {
                let header = unsafe { value.as_ref() };
                if !header.is_immortal() && header.refcount() <= 1 {
                    panic!("[同值重存] dict_set(`{key}`) 的旧值与新值同一个对象、计数只有 {} ✗ ⇒ 替换时会被打死 ✓", header.refcount());
                }
            }
            if dangling_mode() {
                self.assert_live(old_value, &format!("dict_set 旧值（新键 `{key}`）"));
            }
            // SAFETY: 旧值由字典持有，替换后交回本函数。
            unsafe { self.release_object(old_value.as_ptr()) };
            return;
        }
        let stored_key = self.new_str(key);
        // SAFETY: 调用方保证 mapping 存活。
        let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
        dict.insert_hashed(stored_key, value, hash);
    }

    /// 读 dict 的**精确 int 键**为精确 int 值；只接精确 dict（JIT 快路）。
    pub fn dict_int_int_get(&self, mapping: NonNull<Header>, key: i64) -> Option<i64> {
        let dict_type = self.type_named("dict")?;
        if self.type_of(mapping) != dict_type {
            return None;
        }
        let hash = crate::executor::values::hash_i64(key);
        let probe = self.new_int(key);
        let position = self.dict_lookup_hashed(mapping, hash, |existing| {
            crate::executor::values_equal_public(self, existing, probe).unwrap_or(false)
        });
        // SAFETY: probe 是本次新建的引用，比较完归还。
        unsafe { self.release_object(probe.as_ptr()) };
        let position = position?;
        // SAFETY: 类型身份已确认。
        let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
        let value = dict.entry(position)?.1;
        if self.type_of(value) != self.singletons().int_type() {
            return None;
        }
        self.int_value(value)
    }

    /// 写 dict 的**精确 int 键**为精确 int 值；只接精确 dict（JIT 快路）。
    pub fn dict_int_int_set(&self, mapping: NonNull<Header>, key: i64, payload: i64) -> bool {
        let Some(dict_type) = self.type_named("dict") else {
            return false;
        };
        if self.type_of(mapping) != dict_type {
            return false;
        }
        let value = self.new_int(payload);
        self.dict_set_int(mapping, key, value);
        true
    }

    /// 往 `dict` 里按**整数**键写一个值（**接管** `value`；`errorcode` 这类用）。
    pub fn dict_set_int(&self, mapping: NonNull<Header>, key: i64, value: NonNull<Header>) {
        self.zombie_probe(mapping);
        // **借用口径同 [`Self::dict_set`]** ✓（第 275 轮 ✓）。
        unsafe { self.incref_object(value.as_ptr()) };
        let hash = crate::executor::values::hash_i64(key);
        // 先造一个探针键：命中时它只用于比较（比较完归还）；未命中时**直接当存储键**（省一次分配 ✓）。
        let probe = self.new_int(key);
        // **A-0**：`probe` 是全新的 `int` ⇒ 结构比较**不可能**进入容器递归分支（`Err` 不可达：
        // 递归只发生在"两侧同族容器"时）。这里保留 bool 谓词，并用 debug 断言把不可达钉住；
        // 真出现错误时当"不相等"（探测面不抛），错误载荷显式 drop（不静默、不误报）。
        if let Some(position) = self.dict_lookup_hashed(mapping, hash, |existing| {
            match crate::executor::values_equal_public(self, existing, probe) {
                Ok(equal) => equal,
                Err(error) => {
                    debug_assert!(false, "dict_set_int 的 int 探针不该触发递归错误");
                    drop(error);
                    false
                }
            }
        }) {
            // SAFETY: 调用方保证 mapping 是本实例里存活的 dict。
            let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
            // SAFETY: probe 是新引用，比较完即归还。
            unsafe { self.release_object(probe.as_ptr()) };
            if let Some(old_value) = dict.replace_value(position, value) {
                // SAFETY: 旧值由字典持有。
                unsafe { self.release_object(old_value.as_ptr()) };
            }
            return;
        }
        // SAFETY: 调用方保证 mapping 存活。
        let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
        dict.insert_hashed(probe, value, hash);
    }

    /// **按"已算好的哈希 ＋ 匹配谓词"查字典**（`P3-41` round 42 的内部口）：命中给条目下标 ✓。
    ///
    /// 索引惰性建（第一问时 O(n)，之后 O(1)；改键的操作会作废它 ✓）。
    /// 按名字定位（**哈希索引** ✓）：`dict_get`／属性读写／全局名查都走它。
    pub(crate) fn dict_position_by_name_public(
        &self,
        mapping: NonNull<Header>,
        name: &str,
    ) -> Option<usize> {
        let hash = crate::executor::values::hash_text(name);
        self.dict_position_by_name(mapping, name, hash)
    }

    pub(crate) fn  dict_position_by_name(
        &self,
        mapping: NonNull<Header>,
        name: &str,
        hash: u64,
    ) -> Option<usize> {
        self.dict_lookup_hashed(mapping, hash, |existing| {
            self.text_of(existing) == Some(name)
        })
    }

    pub(crate) fn  dict_lookup_hashed(
        &self,
        mapping: NonNull<Header>,
        hash: u64,
        matches: impl Fn(NonNull<Header>) -> bool,
    ) -> Option<usize> {
        // SAFETY: 调用方保证 mapping 存活。
        let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
        dict.ensure_index(|candidate| crate::executor::values::key_hash(self, candidate));
        for position in dict.candidates(hash) {
            if let Some((existing, _)) = dict.entry(position) {
                if matches(existing) {
                    return Some(position);
                }
            }
        }
        None
    }

    /// **带错误传播的** [`Self::dict_lookup_hashed`]（A-0：键比较可能报 `RecursionError`）。
    pub(crate) fn  dict_lookup_hashed_checked(
        &self,
        mapping: NonNull<Header>,
        hash: u64,
        mut matches: impl FnMut(NonNull<Header>) -> Result<bool, crate::ExecError>,
    ) -> Result<Option<usize>, crate::ExecError> {
        // SAFETY: 调用方保证 mapping 存活。
        let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
        dict.ensure_index(|candidate| crate::executor::values::key_hash(self, candidate));
        for position in dict.candidates(hash) {
            if let Some((existing, _)) = dict.entry(position) {
                if matches(existing)? {
                    return Ok(Some(position));
                }
            }
        }
        Ok(None)
    }

    /// **按键对象查字典**（`values_equal` 口径 ✓；不可哈希的键退回线性扫 ✓）。
    /// **按对象键删一项**（round 59，给 `_remove_dead_weakref` 用）：找到就删并归还键值引用 ✓。
    /// 返回是否删掉 ✓。
    pub fn dict_remove_key(
        &self,
        mapping: NonNull<Header>,
        key: NonNull<Header>,
    ) -> Result<bool, crate::ExecError> {
        // SAFETY: mapping 由调用方保证是本实例的 dict（`dict_entries` 口径 ✓）。
        let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
        // **按哈希索引删**（round 256 性能真 bug 修 ✗）：先前这里走 `find_live_position`
        // （**线性扫**）✗ —— `_weakref._remove_dead_weakref` 对**每一个死引用**调一次 ⇒
        // `WeakValueDictionary` 批量失效是 O(n²)（实测 70k 条目的 copy 测试 **154 s** ✗）。
        // 有哈希就查索引（与 `dict_lookup_key` 同口径 ✓），取不到哈希（不可哈希的怪键）才回退线性 ✓。
        let position = match crate::executor::values::key_hash(self, key) {
            Some(hash) => self.dict_lookup_hashed_checked(mapping, hash, |candidate| {
                crate::executor::values::values_equal_public(self, candidate, key)
            })?,
            None => dict.find_live_position_checked(|candidate| {
                crate::executor::values::values_equal_public(self, candidate, key)
            })?,
        };
        let Some(position) = position else {
            return Ok(false);
        };
        // SAFETY: `mapping` 由调用方保证是本实例的 dict（`dict_entries` 刚确认过 ✓）。
        let Some((old_key, old_value)) =
            (unsafe { &*mapping.as_ptr().cast::<DictObject>() }).remove(position)
        else {
            return Ok(false);
        };
        // SAFETY: 这两份引用由字典交出。
        unsafe {
            self.release_object(old_key.as_ptr());
            self.release_object(old_value.as_ptr());
        }
        Ok(true)
    }

    pub fn dict_lookup_key(
        &self,
        mapping: NonNull<Header>,
        key: NonNull<Header>,
    ) -> Result<Option<usize>, crate::ExecError> {
        if let Some(hash) = crate::executor::values::key_hash(self, key) {
            return self.dict_lookup_hashed_checked(mapping, hash, |existing| {
                // **键查找按 `==` 语义**（round 116 真 bug 修 ✗）：先前只比"结构相等" ✗ ⇒
                // 只覆写 `__hash__`／`__eq__` 的用户键（`test_dict.test_str_nonstr` 的 `Key3` ✓）
                // 明明哈希相同却查不到 ✗。先走结构快路（内建标量／字符串 ✓），不中再走**完整
                // `==` 协议**（用户 `__eq__`／反射 ✓）；结构快路的**递归超限**（A-0）照常上抛，
                // 协议异常仍按"不相等"处理（查找面不抛 ✓）。
                if crate::executor::values_equal_public(self, existing, key)? {
                    return Ok(true);
                }
                Ok(crate::executor::protocol::equality_public(self, existing, key).unwrap_or(false))
            });
        }
        // 不可哈希／没覆盖的键 ⇒ 线性兜底（正常路径：设置键时已被拒 ✓）。
        // SAFETY: 调用方保证 mapping 存活。
        let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
        dict.find_live_position_checked(|existing| {
            crate::executor::values_equal_public(self, existing, key)
        })
    }

    /// **可失败的 `dict_lookup_key`**（round 120）：键的 `__hash__`／`__eq__` 抛异常时**原样上抛** ✓
    /// （参照口径：`d[x]`／`x in d` 等遇到 `BadEq`／`HashError` 就抛原异常 ✓ ——
    /// `test_dict.test_bad_key`／`test_unhashable_key` ✓）。入口函数用它；内部索引建构仍用吞错版 ✓。
    pub fn dict_lookup_key_checked(
        &self,
        mapping: NonNull<Header>,
        key: NonNull<Header>,
    ) -> Result<Option<usize>, crate::ExecError> {
        // **round 343 快路**：精确 `int` 键的哈希直接算（见 `exact_int_key_hash`）。通用路要经过
        // `IntValue → BigInt → f64`，而 `BigInt` 的载荷是 `Vec<u32>` ⇒ **每探一个整数键分配一次**。
        let hash = match crate::executor::values::exact_int_key_hash(self, key) {
            Some(hash) => Some(hash),
            None => crate::executor::values::key_hash_checked(self, key)?,
        };
        match hash {
            Some(hash) => {
                // 闭包是 `Fn`（不是 `FnMut`）⇒ 用 `RefCell` 记异常 ✓。
                let error: core::cell::RefCell<Option<crate::ExecError>> =
                    core::cell::RefCell::new(None);
                let found = self.dict_lookup_hashed(mapping, hash, |existing| {
                    // **round 343 快路**：同一哈希的候选若两边都是精确 `int`，比值就够了 ——
                    // 不必再走 `equality_public` 的类型判定（`bool`／int 子类／外部对象
                    // 仍然交回通用路，`True == 1` 一类语义一字不改）。
                    if let Some(same) = crate::executor::values::exact_int_equal(self, existing, key) {
                        return same;
                    }
                    match crate::executor::protocol::equality_public(self, existing, key) {
                        Ok(same) => same,
                        Err(raised) => {
                            let mut slot = error.borrow_mut();
                            if slot.is_none() {
                                *slot = Some(raised);
                            }
                            false
                        }
                    }
                });
                if let Some(raised) = error.into_inner() {
                    return Err(raised);
                }
                Ok(found)
            }
            None => {
                // 不可哈希 ⇒ 线性兜底（设置键时已被拒 ✓）。
                // SAFETY: 调用方保证 mapping 存活。
                let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
                dict.find_live_position_checked(|existing| {
                    crate::executor::values_equal_public(self, existing, key)
                })
            }
        }
    }

    /// 按**字符串**键读 `dict`（**借用**；不存在给 `None`）。
    pub fn dict_get(&self, mapping: NonNull<Header>, key: &str) -> Option<NonNull<Header>> {
        self.dict_get_hashed(mapping, key, crate::executor::values::hash_text(key))
    }

    /// 按**已算好的哈希**读字符串键（round 250 性能，A2-5）：调用方手里有 `co_names` 的预计算
    /// 哈希时（`LOAD_ATTR`／`LOAD_GLOBAL` 一族）不必再每轮 `hash_text` 一遍 ✓。
    pub fn dict_get_hashed(
        &self,
        mapping: NonNull<Header>,
        key: &str,
        hash: u64,
    ) -> Option<NonNull<Header>> {
        let position = self.dict_position_by_name(mapping, key, hash)?;
        // SAFETY: 调用方保证 mapping 存活。
        let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
        dict.entry(position).map(|(_, value)| value)
    }

    /// 按**名字**写 `dict`（**接管** `value` 那份引用；已存在 ⇒ 原位替换并释放旧值 ✓）。
    ///
    /// round 250 性能（A2-5）：先前属性／命名空间写走 `find_live_position` **线性扫**（每次写
    /// 都要遍历整个命名空间 ✗）⇒ 这里走哈希索引；新键用 `insert_hashed`（**增量维护索引** ✓，
    /// 不再 `insert_raw` 把索引整体作废 ✗）。插入顺序语义与旧口径一致（新键在末尾 ✓）。
    pub fn dict_set_owned_by_name(&self, mapping: NonNull<Header>, name: &str, value: NonNull<Header>) {
        self.zombie_probe(mapping);
        // **小字典线性、大字典哈希**（round 250 性能，A2-5）：实例属性字典常只有几个键 ⇒
        // 哈希路径的"建索引＋桶 `Vec` 分配"反而更贵（attr_write 档实测回退 ✗）；命名空间/全局表
        // 很大 ⇒ 哈希索引收益明显 ✓。小字典路径**不算哈希** ✓。
        const SMALL_DICT: usize = 8;
        // SAFETY: 调用方保证 mapping 是本实例的 dict。
        let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
        if dict.len() < SMALL_DICT {
            if let Some(position) =
                dict.find_live_position(|existing| self.text_of(existing) == Some(name))
            {
                if let Some(old) = dict.replace_value(position, value) {
                    // SAFETY: 旧值由字典持有，替换后交回本函数。
                    unsafe { self.release_object(old.as_ptr()) };
                }
                return;
            }
            let key = self.new_str(name);
            dict.insert_raw(key, value);
            return;
        }
        let hash = crate::executor::values::hash_text(name);
        if let Some(position) = self.dict_position_by_name(mapping, name, hash) {
            if let Some(old) = dict.replace_value(position, value) {
                // SAFETY: 旧值由字典持有，替换后交回本函数。
                unsafe { self.release_object(old.as_ptr()) };
            }
            return;
        }
        let key = self.new_str(name);
        dict.insert_hashed(key, value, hash);
    }

    /// 按**名字**从 `dict` 里摘一项（哈希索引 ✓；返回被摘下的键值引用，调用方负责释放）。
    pub fn dict_remove_by_name(
        &self,
        mapping: NonNull<Header>,
        name: &str,
    ) -> Option<(NonNull<Header>, NonNull<Header>)> {
        /// 小字典线性找（不建索引、不算哈希 ✓）。
        const SMALL_DICT: usize = 8;
        // SAFETY: 调用方保证 mapping 是本实例的 dict。
        let dict = unsafe { &*mapping.as_ptr().cast::<DictObject>() };
        let position = if dict.len() < SMALL_DICT {
            dict.find_live_position(|existing| self.text_of(existing) == Some(name))?
        } else {
            self.dict_position_by_name(mapping, name, crate::executor::values::hash_text(name))?
        };
        dict.remove(position)
    }

    /// **`DESIGN.md` §9 第 20 条**：注入平台相关**只读常量**（`errno` 一类）。
    ///
    /// 由 `pyawa-runtime` 在启动时调用；**按名字**查、数字随平台（`CM-20`）。
    /// 注入的是一份**拷贝**，并按名字排序以便二分查找；**不新增能力域**（`REQUIREMENTS.md`）。
    pub fn set_platform_constants(&self, constants: &[(&'static str, i64)]) {
        let mut table: Vec<(&'static str, i64)> = constants.to_vec();
        table.sort_unstable_by_key(|(name, _)| *name);
        *self.platform_constants.borrow_mut() = table;
    }

    /// 设置位数上限（**只存值**；"0 或 ≥ 阈值"的规则由 `sys.set_int_max_str_digits` 把关，
    /// 与参照一致——那条规则报的是 `ValueError`，属脚本可见语义）。
    pub fn set_int_max_str_digits(&self, value: u32) {
        self.int_max_str_digits.set(value);
    }

    /// 记下最近一次抛出的异常（**新引用**，由实例接手）。
    ///
    /// 返回**旧 pending 的 RAII 守卫**（Drop 自动释放）——取代旧 API
    /// `set_pending_exception(..) -> Option<NonNull<Header>>`（那份"由调用方记得还"的义务，
    /// 正是终结器泄漏的根；阶段 2/A 收口）。
    pub fn replace_pending(
        &self,
        exception: Option<NonNull<Header>>,
    ) -> crate::raise_guard::PendingRef {
        let old = self.pending_exception.replace(exception);
        crate::raise_guard::PendingRef::from_old(self, old)
    }

    /// **OM-3**：本实例当前占用的字节数（能力接口不承担预算，见 `CP-8`）。
    pub fn bytes_allocated(&self) -> usize {
        self.bytes_allocated.get()
    }

    /// **OM-3 扩**：设置每实例内存配额（字节；`0` ＝ 不限）。
    ///
    /// 语义：**活着的**分配字节数（[`Self::bytes_allocated`]，释放会减）超过 `limit` ⇒ 分配器置
    /// `memory_hit`，执行器在**下一条指令边界**抛**可捕获的** `MemoryError`（不 abort／不 panic ✓）。
    /// 已用量超过新上限时立即置位（下一次指令边界就抛 ✓）。宿主经 ABI `pa_set_memory_limit`
    /// 调用（ABI-adjacent，发布前定 ✓）。
    pub fn set_memory_limit(&self, limit: usize) {
        self.memory_limit.set(limit);
        self.memory_ceiling.set(limit);
        self.memory_hit.set(limit != 0 && self.bytes_allocated.get() > limit);
    }

    /// 当前每实例内存配额（`0` ＝ 不限）。
    pub fn memory_limit(&self) -> usize {
        self.memory_limit.get()
    }

    /// 配额命中标志（分配器置位；取走后清掉 —— 处理块里还能继续跑，直到再次超限 ✓）。
    pub fn take_memory_hit(&self) -> bool {
        self.memory_hit.replace(false)
    }

    /// **分配记账**（`OM-3` 的唯一入口）：累积字节数并按需置配额命中位 ✓
    /// （判据是 `memory_ceiling`：初始＝上限，每次抛错后抬高一档 `slack` ⇒ 处理块能跑 ✓）。
    pub(crate) fn account_allocation(&self, size: usize) {
        let next = self.bytes_allocated.get().saturating_add(size);
        self.bytes_allocated.set(next);
        if self.memory_limit.get() != 0 && next > self.memory_ceiling.get() {
            self.memory_hit.set(true);
        }
    }

    /// **对象载荷字节**（`OM-3` 扩的释放侧口径）：`str`／`bytes` 的载荷按实际字节算；
    /// 其它类型暂按 0（容器指针数组等由对象头大小近似 —— 如实记，后续按需补 ✓）。
    pub(crate) fn object_payload_bytes(
        &self,
        ty: NonNull<crate::TypeObject>,
        object: NonNull<crate::Header>,
    ) -> usize {
        if self.is_subtype(ty, self.singletons().str_type()) {
            // SAFETY: 类型身份刚确认 ⇒ 载荷是 `StrObject`。
            return unsafe { &*object.as_ptr().cast::<crate::builtin_objects::StrObject>() }
                .wtf8_bytes()
                .len();
        }
        if self
            .hot_type(crate::HotId::Bytes)
            .is_some_and(|bytes| self.is_subtype(ty, bytes))
        {
            // SAFETY: 类型身份刚确认 ⇒ 载荷是 `BytesObject`。
            return unsafe { &*object.as_ptr().cast::<crate::builtin_objects::BytesObject>() }
                .value()
                .len();
        }
        0
    }

    /// **释放记账**（`OM-3` 扩）：结构体字节 ＋ 载荷字节一起减回 ✓（`saturating_sub` 防口径漂移
    /// 下的负数 ✗）。
    pub(crate) fn release_accounting(
        &self,
        ty: NonNull<crate::TypeObject>,
        object: NonNull<crate::Header>,
    ) {
        // SAFETY: ty 由注册表持有。
        let size = unsafe { ty.as_ref() }.instance_size;
        let payload = self.object_payload_bytes(ty, object);
        self.bytes_allocated
            .set(self.bytes_allocated.get().saturating_sub(size + payload));
    }

    /// 每次抛 `MemoryError` 时抬高的余量：`max(64 KiB, limit/16)`（宿主占用上界 ≈ `limit+slack`）。
    pub(crate) fn  memory_slack(&self) -> usize {
        let limit = self.memory_limit.get();
        limit.div_ceil(16).max(64 * 1024)
    }

    /// 构造一次配额异常并**抬高水位**（处理块能继续分配／清理；继续增长则再次抛 ✓）。
    pub fn memory_budget_error(&self) -> crate::ExecError {
        let ceiling = self
            .bytes_allocated
            .get()
            .saturating_add(self.memory_slack());
        self.memory_ceiling.set(ceiling);
        self.memory_hit.set(false);
        self.raise_builtin_error(
            "MemoryError",
            &format!(
                "超出每实例内存配额（上限 {} 字节；已用 {} 字节）",
                self.memory_limit.get(),
                self.bytes_allocated.get()
            ),
        )
    }

    /// **大块分配前的预算检查**（`OM-3` 扩）：明知要再要 `additional` 字节时先问一声 ⇒ 超限直接
    /// 抛 `MemoryError`（不先分配一大块再抛 ✗）。返回的 `Err` 就是**可捕获的** Python 异常 ✓。
    pub fn ensure_memory_budget(&self, additional: usize) -> Result<(), crate::ExecError> {
        if self.memory_limit.get() != 0
            && self.bytes_allocated.get().saturating_add(additional) > self.memory_ceiling.get()
        {
            return Err(self.memory_budget_error());
        }
        Ok(())
    }

    /// 配额已命中 ⇒ 抛 `MemoryError`（取走命中位；执行器边界与大块分配循环共用 ✓）。
    pub fn enforce_memory_quota(&self) -> Result<(), crate::ExecError> {
        if self.take_memory_hit() {
            return Err(self.memory_budget_error());
        }
        Ok(())
    }

    /// **OM-26**：设置阈值三元组。`t0` **0 会被拒绝**——那等于每次分配都回收；
    /// `t1`／`t2` 只存不生效（单代，**临时**）。
    pub fn set_gc_threshold(&self, threshold: (usize, usize, usize)) {
        assert!(threshold.0 > 0, "OM-26：阈值必须可配置且不为 0");
        self.gc_threshold.set(threshold);
        // **配额计数一并归零**（第 309 轮）：阈值是"**从设定那一刻**起再过多少次分配就回收" ✓ ——
        // 归零前，引导期（含本轮给 `object` 挂 `__hash__` 那两个原生对象 ✓）的分配会把计数顶到
        // 阈值之上 ✗ ⇒ 判据一旦设定就**立刻**满足 ⇒ 自回收的时机变得不可预期 ✗
        // （`object_model.rs` 的 `auto_collection_triggers_at_threshold` 当场变红 ✓）。
        self.gc_alloc_count.set(0);
        self.gc_next_collect.set(threshold.0);
        // 用户设定的阈值是"要立刻生效"的：退避倍数归 1（否则上一轮的放大还会压着）。
        self.gc_step_scale.set(1);
    }
}
