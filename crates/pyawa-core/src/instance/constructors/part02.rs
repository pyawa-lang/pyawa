// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Instance {
    /// **记一份 `mappingproxy` 的来源类型**（round 114）。
    pub fn register_mappingproxy_source(
        &self,
        proxy: NonNull<Header>,
        source_type: NonNull<crate::TypeObject>,
    ) {
        self.mappingproxy_sources
            .borrow_mut()
            .insert(proxy.as_ptr() as usize, source_type);
    }

    /// 取 `mappingproxy` 的来源类型（没有 ⇒ `None`：来源就是普通 dict ✓）。
    pub fn mappingproxy_source(&self, proxy: NonNull<Header>) -> Option<NonNull<crate::TypeObject>> {
        self.mappingproxy_sources
            .borrow()
            .get(&(proxy.as_ptr() as usize))
            .copied()
    }

    /// **`iter(callable, sentinel)`**（round 85）：造一个 `callable_iterator`（**新引用** ✓、
    /// 两格引用各 retain 一份 ✓）。
    pub fn new_callable_iterator(
        &self,
        callable: NonNull<Header>,
        sentinel: NonNull<Header>,
    ) -> NonNull<Header> {
        let ty = self.hot_type(HotId::CallableIterator)
            .expect("callable_iterator 在引导期已登记");
        // SAFETY: 调用方保证两者存活；本对象各持一份。
        unsafe {
            self.incref_object(callable.as_ptr());
            self.incref_object(sentinel.as_ptr());
        }
        self.alloc(crate::builtin_objects::CallableIteratorObject::new(
            ty, callable, sentinel, core::cell::Cell::new(false),
        ))
        .into_raw()
        .cast::<Header>()
    }

    /// **登记一个"活视图" `mappingproxy`**（round 125）：`.mapping` 用 ✓。
    pub fn register_mappingproxy_live(&self, proxy: NonNull<Header>, source: NonNull<Header>) {
        // **源要持一份强引用**（round 195 真 bug 修 ✗）：先前只记**裸指针** ⇒ 源字典先死、
        // 代理还活着时 `sync_mappingproxy` 会读已释放的源（UAF）✗。
        // SAFETY: source 由调用方保证存活；登记表要自己那份。
        unsafe { self.incref_object(source.as_ptr()) };
        if let Some(previous) = self
            .mappingproxy_live
            .borrow_mut()
            .insert(proxy.as_ptr() as usize, source)
        {
            // SAFETY: 被顶下来的那份由登记表持有。
            unsafe { self.release_object(previous.as_ptr()) };
        }
    }

    /// **代理释放时的注销**（round 195）：把活视图登记与来源类型都摘掉，并**归还源的那份强引用** ✓。
    ///
    /// 不注销的后果（实测）：代理地址被之后的新 dict 复用 ⇒ `sync_mappingproxy` 拿**陈旧登记**
    /// 把老源（`test_views_mapping` 里 `d["foo"]="bar"]`）的条目**拷进新 dict** ⇒
    /// `{} != {'foo':'bar'}` 那种"陈旧内容"随机出现 ✗（`test_dict.test_constructor` 2/5 偶发）。
    pub fn forget_mappingproxy(&self, proxy: *mut crate::Header) {
        let address = proxy as usize;
        if let Some(source) = self.mappingproxy_live.borrow_mut().remove(&address) {
            // SAFETY: 登记表持有的一份。
            unsafe { self.release_object(source.as_ptr()) };
        }
        self.mappingproxy_sources.borrow_mut().remove(&address);
    }

    /// 取 `mappingproxy` 的活来源（没有 ⇒ `None`）。
    pub fn mappingproxy_live_source(&self, proxy: NonNull<Header>) -> Option<NonNull<Header>> {
        self.mappingproxy_live
            .borrow()
            .get(&(proxy.as_ptr() as usize))
            .copied()
    }

    /// **把活视图代理的快照与源字典同步**（round 125）：`m == d` 一类入口先调 ✓。
    /// 旧条目逐项归还（借用视图 ⇒ 需要自己 retain 新的）✓。
    pub fn sync_mappingproxy(&self, proxy: NonNull<Header>) {
        // **只对真的是 `mappingproxy` 的对象同步**（round 195；调用点在 `==` 上，操作数可能是普通 dict
        // ⇒ 陈旧地址登记会把普通 dict 当成活视图 ✗）。
        let is_proxy = self.hot_type(HotId::MappingProxy)
            .is_some_and(|proxy_type| self.type_of(proxy) == proxy_type);
        if !is_proxy {
            return;
        }
        let Some(source) = self.mappingproxy_live_source(proxy) else {
            return;
        };
        // **源必须还活着**（强引用已在登记时持有 ⇒ 正常不会死；这里再兜一层，防"登记前就死"的旧路径）✓。
        if !self.is_live_address(source) {
            self.forget_mappingproxy(proxy.as_ptr());
            return;
        }
        let Some(entries) = self.dict_entries(source) else {
            return;
        };
        // SAFETY: proxy 是 mappingproxy（DictObject 同构布局）✓。
        let dict = unsafe { &*proxy.as_ptr().cast::<crate::builtin_objects::DictObject>() };
        // 清掉旧快照（键值各一份引用要归还 ✓）。
        let old_entries = dict.entries();
        dict.entries.borrow_mut().clear();
        dict.hashes.borrow_mut().clear();
        dict.deleted.set(0);
        for (key, value) in old_entries {
            // SAFETY: 旧引用由代理持有。
            unsafe {
                self.release_object(key.as_ptr());
                self.release_object(value.as_ptr());
            }
        }
        for (key, value) in entries {
            // SAFETY: 键值由源 dict 持有；代理要自己那两份。
            unsafe {
                self.incref_object(key.as_ptr());
                self.incref_object(value.as_ptr());
            }
            self.dict_insert_raw(proxy, key, value);
        }
    }

    /// **按来源类型"复制"一份映射**（round 114）：`mappingproxy.copy()` 用 ✓ ——
    /// 来源是 `OrderedDict` 一类 ⇒ 构造它的新实例 ✓（pprint 的 `mappingproxy(OrderedDict([...]))` ✓）；
    /// 来源是普通 dict ⇒ 新 dict ✓。
    pub fn mappingproxy_copy_like(&self, proxy: NonNull<Header>) -> Option<NonNull<Header>> {
        let entries = self.dict_entries(proxy)?;
        let dict = self.new_dict();
        for (key, value) in entries {
            self.dict_insert_raw(dict, self.retain(key), self.retain(value));
        }
        match self.mappingproxy_source(proxy) {
            None => Some(dict),
            Some(source_type) => {
                // 调来源类型的构造函数（`OrderedDict(dict)` ✓）；实参所有权**转移**给调用 ✓。
                let result = crate::executor::call::call_callable(
                    self,
                    source_type.cast::<Header>(),
                    None,
                    vec![dict],
                    Vec::new(),
                    0,
                );
                match result {
                    Ok(value) => Some(value),
                    Err(error) => {
                        // 构造失败 ⇒ 退普通 dict（如实降级 ✓；正常类不会到这里）。
                        // **探针丢异常要还引用**（round 198 真泄漏修 ✗）。
                        crate::executor::runtime::discard_error(self, &error);
                        self.release(dict);
                        None
                    }
                }
            }
        }
    }

    /// **把一份 dict 包成 `mappingproxy`**（round 112；`type.__dict__` 那条读法用 ✓）：
    /// 载荷是**复制**的条目（本层如实登记为快照 ✓）。
    pub fn mappingproxy_of(&self, source: NonNull<Header>) -> Option<NonNull<Header>> {
        let class = self.hot_type(HotId::MappingProxy)?;
        let entries = self.dict_entries(source)?;
        let copied: Vec<(NonNull<Header>, NonNull<Header>)> = entries
            .into_iter()
            .map(|(key, value)| {
                // SAFETY: 借用视图 ⇒ 新字典各持一份。
                unsafe {
                    self.incref_object(key.as_ptr());
                    self.incref_object(value.as_ptr());
                }
                (key, value)
            })
            .collect();
        Some(
            self.alloc(DictObject::new(class, core::cell::RefCell::new(copied)))
                .into_raw()
                .cast::<Header>(),
        )
    }
}

/// `mappingproxy` 的 `repr`：`mappingproxy({...})` ✓（内层照 dict 的 repr）。
pub unsafe fn mappingproxy_repr(
    ptr: *mut Header,
    instance: &Instance,
) -> Result<String, crate::ExecError> {
    let object = NonNull::new(ptr).expect("调用方保证非空");
    // **有来源类型**（`OrderedDict` 等）⇒ 内层照它的 repr ✓（`mappingproxy(OrderedDict([...]))` ✓）。
    if instance.mappingproxy_source(object).is_some() {
        if let Some(copied) = instance.mappingproxy_copy_like(object) {
            // SAFETY: copied 是新引用。
            let text = instance.object_repr(copied);
            unsafe { instance.release_object(copied.as_ptr()) };
            return Ok(format!("mappingproxy({})", text?));
        }
    }
    // SAFETY: 载荷与 dict 同构。
    let inner = unsafe { crate::builtin_objects::dict_repr(ptr, instance) }?;
    Ok(format!("mappingproxy({inner})"))
}

/// **`mappingproxy.copy()`**（round 114）：交**按来源类型复制**的映射 ✓（见
/// [`Instance::mappingproxy_copy_like`]）。
pub(crate) fn mappingproxy_copy_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, crate::ExecError> {
    let (receiver, _) = crate::builtin_objects::container_receiver(bound, args);
    let Some(proxy) = receiver else {
        return Err(instance.raise_builtin_error("TypeError", "copy() 需要 mappingproxy"));
    };
    instance
        .mappingproxy_copy_like(proxy)
        .ok_or_else(|| instance.raise_builtin_error("TypeError", "mappingproxy 的载荷不是映射"))
}

/// **`mappingproxy` 的属性面**：`copy` 走自己的实现 ✓，其余委托 `dict_getattr` ✓。
pub unsafe fn mappingproxy_getattr(
    ptr: *mut Header,
    name: &str,
    instance: &Instance,
) -> Option<NonNull<Header>> {
    if name == "copy" {
        let method_type = instance.hot_type(HotId::BuiltinFunctionOrMethod)
            .expect("builtin_function_or_method 已登记");
        let native = instance.alloc(BuiltinFunctionObject::new(
            method_type,
            "copy",
            core::cell::Cell::new(mappingproxy_copy_native),
        ));
        let native_raw = native.into_raw().cast::<Header>();
        // SAFETY: 方法对象要自己那份 self。
        unsafe { instance.incref_object(ptr) };
        let bound = instance.alloc(crate::MethodObject::new(
            instance.hot_type(HotId::Method).expect("method 已登记"),
            native_raw,
            unsafe { NonNull::new_unchecked(ptr) },
        ));
        return Some(bound.into_raw().cast::<Header>());
    }
    // SAFETY: 契约同上（槽位保证 ptr 是本类型族存活对象）。
    unsafe { crate::builtin_objects::dict_getattr(ptr, name, instance) }
}
