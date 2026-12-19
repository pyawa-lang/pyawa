// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl DictObject {
    pub fn tombstone() -> (NonNull<Header>, NonNull<Header>) {
        let dangling = NonNull::<Header>::dangling();
        (dangling, dangling)
    }

    pub fn is_tombstone(key: NonNull<Header>) -> bool {
        key == NonNull::<Header>::dangling()
    }

    pub fn next_live_entry(
        &self,
        from: usize,
    ) -> Option<(usize, (NonNull<Header>, NonNull<Header>))> {
        let entries = self.entries.borrow();
        for position in from..entries.len() {
            let entry = entries[position];
            if !Self::is_tombstone(entry.0) {
                return Some((position, entry));
            }
        }
        None
    }

    /// 最后一个活条目（跳过墓碑；给 `popitem`／`clear` 一类"从尾部取"的调用 ✓）。
    pub fn last_live_entry(&self) -> Option<(usize, (NonNull<Header>, NonNull<Header>))> {
        let entries = self.entries.borrow();
        for position in (0..entries.len()).rev() {
            let entry = entries[position];
            if !Self::is_tombstone(entry.0) {
                return Some((position, entry));
            }
        }
        None
    }

    pub fn find_live_position(
        &self,
        predicate: impl Fn(NonNull<Header>) -> bool,
    ) -> Option<usize> {
        let entries = self.entries.borrow();
        for (position, (key, _)) in entries.iter().enumerate() {
            if Self::is_tombstone(*key) {
                continue;
            }
            if predicate(*key) {
                return Some(position);
            }
        }
        None
    }

    /// **带错误传播的** [`Self::find_live_position`]（A-0：键比较可能报 `RecursionError`）。
    ///
    /// 调用方**必须**传播错误；**禁止**包装成 `false`（那会把"递归超限"伪装成"找不到键"）。
    pub fn find_live_position_checked(
        &self,
        mut predicate: impl FnMut(NonNull<Header>) -> Result<bool, crate::ExecError>,
    ) -> Result<Option<usize>, crate::ExecError> {
        let entries = self.entries.borrow();
        for (position, (key, _)) in entries.iter().enumerate() {
            if Self::is_tombstone(*key) {
                continue;
            }
            if predicate(*key)? {
                return Ok(Some(position));
            }
        }
        Ok(None)
    }

    pub(crate) fn  compact_if_needed(&self) {
        let deleted = self.deleted.get();
        if deleted < 32 || deleted * 2 < self.entries.borrow().len() {
            return;
        }
        let mut entries = self.entries.borrow_mut();
        let mut hashes = self.hashes.borrow_mut();
        // **容量用饱和减法**（round 213 真 panic 修 ✗）：有的 dict 是"直接搬 entries"造出来的
        // （`mappingproxy_new` 一类 ✓，`hashes` 为空 ✓）⇒ `hashes.len() - deleted` 会**下溢**成
        // 天文数字 ⇒ `Vec::with_capacity` 报 `capacity overflow` panic ✗（`test_collections` 的
        // `TestNamedTuple.test_name_conflicts` 实测 ✓）。饱和减法 + 逐位置取 hash 兜底即可 ✓。
        let mut kept_entries: Vec<(NonNull<Header>, NonNull<Header>)> =
            Vec::with_capacity(entries.len().saturating_sub(deleted));
        let mut kept_hashes: Vec<u64> =
            Vec::with_capacity(hashes.len().saturating_sub(deleted));
        for (position, entry) in entries.iter().enumerate() {
            if Self::is_tombstone(entry.0) {
                continue;
            }
            kept_entries.push(*entry);
            kept_hashes.push(hashes.get(position).copied().unwrap_or(u64::MAX));
        }
        *entries = kept_entries;
        *hashes = kept_hashes;
        self.deleted.set(0);
        self.invalidate_index();
    }

    /// **替换某一项的值**（第 147 轮，`dict.update`／`setdefault` 用 ✓）：返回**旧值** ✓，
    /// 由调用方归还引擎 ✓（本对象不再持有它 ✓）。
    pub fn set_value_at(&self, index: usize, value: NonNull<Header>) -> Option<NonNull<Header>> {
        let mut entries = self.entries.borrow_mut();
        let entry = entries.get_mut(index)?;
        Some(core::mem::replace(&mut entry.1, value))
    }

    /// **键集版本号**（迭代器用它检测"迭代中改字典" ✓）。
    pub fn version(&self) -> u64 {
        self.version.get()
    }

    /// 记一次**键集变化**（插入／删除；改值不算 ✓）。
    pub(crate) fn  bump_version(&self) {
        self.version.set(self.version.get().wrapping_add(1));
    }

    /// **作废查找索引**（改键的操作用；下一轮查找再惰性重建 ✓）。
    pub(crate) fn  invalidate_index(&self) {
        *self.index.borrow_mut() = None;
    }

    /// **确保查找索引已建**（`P3-41` round 42）：`hash_of` 由 `Instance` 给（core 里唯一的
    /// 哈希口径 `values::key_hash` ✓ —— 与 `values_equal` 同源）。
    pub fn ensure_index(&self, hash_of: impl Fn(NonNull<Header>) -> Option<u64>) {
        if self.index.borrow().is_some() {
            return;
        }
        let built = {
            let entries = self.entries.borrow();
            let hashes = self.hashes.borrow();
            let mut map: crate::fast_hash::FastMap<u64, Vec<usize>> =
                crate::fast_hash::FastMap::default();
            for (position, (key, _)) in entries.iter().enumerate() {
                if Self::is_tombstone(*key) {
                    continue;
                }
                // **优先用缓存哈希**（参照只算一次 `__hash__` ✓）；哨兵才现算 ✓。
                let cached = hashes.get(position).copied().filter(|hash| *hash != u64::MAX);
                if let Some(hash) = cached.or_else(|| hash_of(*key)) {
                    map.entry(hash).or_default().push(position);
                }
            }
            map
        };
        *self.index.borrow_mut() = Some(built);
    }

    /// 某个哈希桶里的候选条目下标（**拷贝**；桶通常只有一条 ✓）。
    pub fn candidates(&self, hash: u64) -> Vec<usize> {
        self.index
            .borrow()
            .as_ref()
            .and_then(|map| map.get(&hash).cloned())
            .unwrap_or_default()
    }

    /// **带哈希插入**（调用方已算好键哈希；索引存在时**增量更新** ✓ —— 这样"边插边查"的
    /// 造表过程也是 O(1)／次，而不是每次作废重建 ✓）。
    pub fn insert_hashed(
        &self,
        key: NonNull<Header>,
        value: NonNull<Header>,
        hash: u64,
    ) -> usize {
        self.bump_version();
        let position = {
            let mut entries = self.entries.borrow_mut();
            let position = entries.len();
            entries.push((key, value));
            self.hashes.borrow_mut().push(hash);
            position
        };
        if let Some(index) = self.index.borrow_mut().as_mut() {
            index.entry(hash).or_default().push(position);
        }
        position
    }

    /// **摘掉某一项**（第 147 轮，`dict.pop` 用 ✓）：键与值**各一份引用转交**调用方 ✓。
    pub fn remove_at(&self, index: usize) -> Option<(NonNull<Header>, NonNull<Header>)> {
        self.bump_version();
        // **索引增量更新而不是整体作废**（round 156 性能）：墓碑保住"位置不变" ✓ ⇒ 删一项只需把
        // 该位置从它那个哈希桶里摘掉 ✓。先前每次删除都 `invalidate_index` ⇒ 下一次查找重建整张索引
        // 是 O(n) ⇒ `WeakKeyDictionary` 的 20k 次删除 O(n²)（实测 17 s ✓）。
        let hash = {
            let hashes = self.hashes.borrow();
            hashes.get(index).copied().unwrap_or(u64::MAX)
        };
        let removed = {
            let mut entries = self.entries.borrow_mut();
            let slot = entries.get_mut(index)?;
            if Self::is_tombstone(slot.0) {
                return None;
            }
            core::mem::replace(slot, Self::tombstone())
        };
        {
            let mut hashes = self.hashes.borrow_mut();
            if let Some(slot) = hashes.get_mut(index) {
                *slot = u64::MAX;
            }
        }
        if hash != u64::MAX {
            if let Some(index_map) = self.index.borrow_mut().as_mut() {
                if let Some(bucket) = index_map.get_mut(&hash) {
                    bucket.retain(|position| *position != index);
                }
            }
        }
        self.deleted.set(self.deleted.get() + 1);
        self.compact_if_needed();
        Some(removed)
    }

    /// 见 [`TupleObject::slots`]。
    pub fn slots() -> Slots {
        Slots::new(Self::dealloc)
            .with_traverse(dict_traverse)
            .with_clear(dict_clear)
    }

    pub fn len(&self) -> usize {
        self.entries.borrow().len().saturating_sub(self.deleted.get())
    }

    pub fn raw_len(&self) -> usize {
        self.entries.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn entry(&self, index: usize) -> Option<(NonNull<Header>, NonNull<Header>)> {
        let entry = self.entries.borrow().get(index).copied()?;
        if Self::is_tombstone(entry.0) {
            None
        } else {
            Some(entry)
        }
    }

    /// 全部条目（**借用**的副本）。
    pub fn entries(&self) -> Vec<(NonNull<Header>, NonNull<Header>)> {
        // **这里是上限榜 `-6`（SIGABRT）族的落点** ✓（第 82 轮用 `RUST_BACKTRACE=1` 抓到 ✓）：
        //   `core::ptr::copy_nonoverlapping::<(NonNull<Header>, NonNull<Header>)>`
        //     ← `[…].to_vec` ← `Vec<…>::clone` ← **本函数**
        //     ← `executor::protocol::lookup_in_mapping` ← `execute` ← `run_class_body` ← `build_class_native` ✓
        // ⇒ std 的 `copy_nonoverlapping` **前置条件被违反** ⇒ **非展开 panic** ⇒ **abort**（拿不到回溯 ✗）。
        // 本函数只是 `RefCell<Vec<…>>::borrow().clone()` ✓ ⇒ 唯一解释是**这个 `DictObject` 已被释放**、
        // 内存被别的东西复用（实测是字符串：那些"长度"的十六进制里含 `__cod__`／`name` ✓）
        // ⇒ **释放后使用** ✓。与 `Lib/re/__init__.py` 顶层就能触发 ✓、两次运行值不同 ✓、以及
        // `PYAWA_QUARANTINE=1`／`PYAWA_DANGLING=1` 下症状相同 ✓ 完全相符 ✓。
        // **试过的诊断** ✗：在本函数里查 `Vec` 自诉的 `len`／`capacity`／指针自洽性 —— **不响** ✓
        //（对象整体悬垂时，读到的字段可能"自洽" ✗），而且本函数在**查找热路径**上 ✓ ⇒ 白付开销 ✗
        // ⇒ 撤掉守卫、只留这段注记 ✓。**下一步**：从 `run_class_body`／`build_class_native` 这一侧
        // 核**命名空间字典的所有权**（谁提前把它释放了 ✓），而不是在这里加检查 ✓。
        self.entries
            .borrow()
            .iter()
            .copied()
            .filter(|(key, _)| !Self::is_tombstone(*key))
            .collect()
    }

    /// 找某个键的位置（按指针；值相等的查找在 `executor` 里做）。
    pub fn position_of_ptr(&self, key: NonNull<Header>) -> Option<usize> {
        self.entries
            .borrow()
            .iter()
            .position(|(candidate, _)| !Self::is_tombstone(*candidate) && *candidate == key)
    }

    /// 追加一个**新引用**的键值对（不查重；调用方先用"值相等"查过）。
    ///
    /// **作废查找索引**（改键了 ✓）；走 [`Self::insert_hashed`] 的调用方可以保住索引 ✓。
    pub fn insert_raw(&self, key: NonNull<Header>, value: NonNull<Header>) {
        self.bump_version();
        self.invalidate_index();
        self.entries.borrow_mut().push((key, value));
        self.hashes.borrow_mut().push(u64::MAX);
    }

    /// 替换第 `index` 项的值（**新引用**），返回旧值（调用方负责释放）。
    pub fn replace_value(
        &self,
        index: usize,
        value: NonNull<Header>,
    ) -> Option<NonNull<Header>> {
        self.entries
            .borrow_mut()
            .get_mut(index)
            .map(|slot| core::mem::replace(&mut slot.1, value))
    }

    /// 删除第 `index` 项，返回 `(键, 值)`（调用方负责释放这两份引用）。
    pub fn remove(&self, index: usize) -> Option<(NonNull<Header>, NonNull<Header>)> {
        self.remove_at(index)
    }

    /// 写入一个**新引用**的键值对；键已存在时替换值并交出旧值（调用方负责释放）。
    pub fn insert(
        &self,
        key: NonNull<Header>,
        value: NonNull<Header>,
    ) -> Option<NonNull<Header>> {
        self.invalidate_index();
        let mut entries = self.entries.borrow_mut();
        if let Some(slot) = entries
            .iter_mut()
            .find(|(candidate, _)| *candidate == key)
            .map(|slot| &mut slot.1)
        {
            return Some(core::mem::replace(slot, value));
        }
        self.bump_version();
        entries.push((key, value));
        self.hashes.borrow_mut().push(u64::MAX);
        None
    }
}

/// `OM-40`：列出元组元素。
pub(crate) unsafe fn tuple_traverse(ptr: *mut Header, visit: &mut dyn FnMut(*mut Header)) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    let object = unsafe { &*ptr.cast::<TupleObject>() };
    for value in object.items() {
        visit(value.as_ptr());
    }
}

/// `OM-40`／`OM-20` ②：交出元组元素。
pub(crate) unsafe fn tuple_clear(ptr: *mut Header, instance: &Instance) {
    // SAFETY: 调用方保证 ptr 指向本类型的存活对象。
    // **元组同样要腾空** ✗（第 206 轮修复 ✓；`items` 是普通 `Vec` ⇒ 可变借用取走 ✓）。
    let object = unsafe { &mut *ptr.cast::<TupleObject>() };
    for value in core::mem::take(&mut object.items) {
        // SAFETY: 该引用由本对象持有。
        unsafe { instance.release_object(value.as_ptr()) };
    }
}

impl DequeObject {
    /// 见 [`TupleObject::slots`]。
    pub fn slots() -> Slots {
        Slots::new(Self::dealloc)
            .with_traverse(deque_traverse)
            .with_clear(deque_clear)
            .with_repr(deque_repr)
    }

    /// 元素（**借用**）。
    pub fn items(&self) -> Vec<NonNull<Header>> {
        self.items.borrow().clone()
    }

    /// 长度。
    pub fn len(&self) -> usize {
        self.items.borrow().len()
    }

    /// **按位置取元素**（**借用**；越界给 `None`）——`deque[i]` 的下标读走它 ✓。
    pub fn item(&self, position: usize) -> Option<NonNull<Header>> {
        self.items.borrow().get(position).copied()
    }

    /// **按位置换元素**（**接管**新引用，返回被换下的旧值由调用方释放）——`deque[i] = v` 走它 ✓。
    pub fn replace(&self, position: usize, value: NonNull<Header>) -> Option<NonNull<Header>> {
        let mut items = self.items.borrow_mut();
        let slot = items.get_mut(position)?;
        let old = *slot;
        *slot = value;
        Some(old)
    }

    /// `maxlen` 的**原始**值（`usize::MAX` ＝ 不限 ✓）。
    pub fn raw_maxlen(&self) -> usize {
        self.maxlen.get()
    }

    /// **设置 `maxlen` 并按需裁掉头部**（round 114）：`deque([1,2,3], maxlen=2)` 的关键字
    /// 在 `__init__` 里才拿到（`NewFn` 没有关键字一路 ✗）⇒ 设完要把超出的头部丢掉 ✓。
    pub fn set_raw_maxlen(&self, instance: &Instance, maxlen: usize) {
        self.maxlen.set(maxlen);
        let mut items = self.items.borrow_mut();
        while items.len() > maxlen {
            let dropped = items.remove(0);
            // SAFETY: dropped 由本对象持有；这份引用交还实例 ✓。
            unsafe { instance.release_object(dropped.as_ptr()) };
        }
    }

    /// 末尾压入（**接管**一份引用 ✓）；超过 `maxlen` 时从另一端丢一个 ✓（丢了就释放 ✓）。
    pub fn push_back(&self, instance: &Instance, value: NonNull<Header>) {
        let mut items = self.items.borrow_mut();
        items.push(value);
        if items.len() > self.maxlen.get() {
            let dropped = items.remove(0);
            // SAFETY: dropped 由本对象持有；这份引用交还实例 ✓。
            unsafe { instance.release_object(dropped.as_ptr()) };
        }
    }

    /// 头部压入（同上 ✓）。
    pub fn push_front(&self, instance: &Instance, value: NonNull<Header>) {
        let mut items = self.items.borrow_mut();
        items.insert(0, value);
        if items.len() > self.maxlen.get() {
            let dropped = items.pop().expect("刚插过，非空");
            // SAFETY: 同上。
            unsafe { instance.release_object(dropped.as_ptr()) };
        }
    }
}


/// 取 `deque` 的 `self`（方法契约保证有 ✓）**与新引用**的实参表。
macro_rules! deque_self {
    ($instance:expr, $bound:expr, $args:expr, $name:literal) => {{
        let Some(owner) = $bound else {
            return Err($instance.raise_builtin_error("TypeError", concat!($name, " 缺少 self")));
        };
        // SAFETY: owner 由方法对象持有，存活。
        let object = unsafe { &*owner.as_ptr().cast::<DequeObject>() };
        (object, owner)
    }};
}
pub(crate) use deque_self;

/// 见 [`tuple_traverse`]（键与值都要列）。
pub(crate) unsafe fn dict_traverse(ptr: *mut Header, visit: &mut dyn FnMut(*mut Header)) {
    // SAFETY: 同上。
    let object = unsafe { &*ptr.cast::<DictObject>() };
    for (key, value) in object.entries() {
        visit(key.as_ptr());
        visit(value.as_ptr());
    }
}

/// 见 [`tuple_clear`]（键与值都要交出）。
pub(crate) unsafe fn dict_clear(ptr: *mut Header, instance: &Instance) {
    // SAFETY: 同上。
    let object = unsafe { &*ptr.cast::<DictObject>() };
    for (key, value) in object.entries() {
        unsafe {
            instance.release_object(key.as_ptr());
            instance.release_object(value.as_ptr());
        }
    }
    object.entries.borrow_mut().clear();
    object.hashes.borrow_mut().clear();
    object.deleted.set(0);
}

