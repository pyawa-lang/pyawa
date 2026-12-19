// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
impl Instance {
    /// **含用户类型的动态可达性**（round 99，仅用于"孤儿类型判定"，不用于释放）：候选＝回收链表 ∪
    /// 用户类型；类型的外部计数减 1（注册表那份不算根 ✓）；类型只把**字典**算作计数边（bases／mro 是
    /// 裸指针 ✓）；标记边额外走 `header.ty()` 与类型的 dict／bases／mro ✓。返回**不可达地址集合**。
    pub(crate) fn  find_unreachable_dynamic_user_types(&self) -> std::collections::HashSet<usize> {
        let user_types = self.user_type_headers();
        let mut candidates = self.gc_headers();
        for ty in &user_types {
            if !candidates.iter().any(|entry| entry.as_ptr() == ty.as_ptr()) {
                candidates.push(*ty);
            }
        }
        if candidates.is_empty() {
            return std::collections::HashSet::new();
        }
        // **O(1) 判类型**（round 110）：先前对每个候选线性扫 `user_types`（O(H·U)）✗。
        let user_type_set: std::collections::HashSet<usize> =
            user_types.iter().map(|entry| entry.as_ptr() as usize).collect();
        let is_type = |candidate: &NonNull<Header>| {
            user_type_set.contains(&(candidate.as_ptr() as usize))
        };
        let index: std::collections::HashMap<usize, usize> = candidates
            .iter()
            .enumerate()
            .map(|(position, candidate)| (candidate.as_ptr() as usize, position))
            .collect();
        let mut external: Vec<u32> = candidates
            .iter()
            .map(|candidate| {
                // SAFETY: 候选存活。
                let mut count = unsafe { candidate.as_ref() }.refcount();
                if is_type(candidate) {
                    count = count.saturating_sub(1);
                }
                count
            })
            .collect();
        let mut counted: Vec<Vec<*mut Header>> = Vec::with_capacity(candidates.len());
        for candidate in &candidates {
            let children: Vec<*mut Header> = if is_type(candidate) {
                // SAFETY: 候选存活。
                let type_object = unsafe { &*candidate.as_ptr().cast::<crate::TypeObject>() };
                let mut only_dict = Vec::new();
                if let Some(dict) = type_object.dict() {
                    only_dict.push(dict.as_ptr() as *mut Header);
                }
                only_dict
            } else {
                self.children_of(*candidate)
            };
            counted.push(children);
        }
        for children in &counted {
            for child in children {
                let child_address = *child as *mut Header as usize;
                if let Some(&child_position) = index.get(&child_address) {
                    external[child_position] = external[child_position].saturating_sub(1);
                }
            }
        }
        let mut marked = vec![false; candidates.len()];
        let mut stack: Vec<usize> = (0..candidates.len()).filter(|i| external[*i] > 0).collect();
        // **解释器栈上的帧 ＋ sys.modules 里的模块对象**都是根（round 125／126）✓。
        let mut extra_roots = self.interpreter_stack_roots();
        extra_roots.extend(self.module_roots());
        for address in extra_roots {
            if let Some(&position) = index.get(&address) {
                if !marked[position] {
                    stack.push(position);
                }
            }
        }
        let debug_mark = crate::diag::flag_site!("PYAWA_MARK_DEBUG");
        let mut marked_from: Vec<Option<usize>> = if debug_mark {
            vec![None; candidates.len()]
        } else {
            Vec::new()
        };
        while let Some(position) = stack.pop() {
            if marked[position] {
                continue;
            }
            marked[position] = true;
            let candidate = candidates[position];
            let mut children = counted[position].clone();
            // SAFETY: 候选存活。
            let own_type = unsafe { candidate.as_ref() }.ty();
            children.push(own_type.as_ptr() as *mut Header);
            if is_type(&candidate) {
                // SAFETY: 候选是用户类型。
                let type_object = unsafe { &*candidate.as_ptr().cast::<crate::TypeObject>() };
                if let Some(dict) = type_object.dict() {
                    children.push(dict.as_ptr() as *mut Header);
                }
                for base in type_object.bases() {
                    children.push(base.as_ptr() as *mut Header);
                }
                for entry in type_object.mro() {
                    children.push(entry.as_ptr() as *mut Header);
                }
            }
            for child in children {
                let child_address = child as *mut Header as usize;
                if let Some(&child_position) = index.get(&child_address) {
                    if !marked[child_position] {
                        if debug_mark && marked_from[child_position].is_none() {
                            marked_from[child_position] = Some(position);
                        }
                        stack.push(child_position);
                    }
                }
            }
        }
        if debug_mark {
            for (position, candidate) in candidates.iter().enumerate() {
                // SAFETY: 候选存活。
                let ty = unsafe { candidate.as_ref() }.ty();
                let name = unsafe { ty.as_ref() }.name().to_owned();
                if name == "A" && marked[position] {
                    let mut chain: Vec<String> = Vec::new();
                    let mut at = position;
                    let mut root: Option<usize> = None;
                    for _ in 0..10 {
                        let Some(previous) = marked_from[at] else { break };
                        let pty = unsafe { candidates[previous].as_ref() }.ty();
                        let pname = unsafe { pty.as_ref() }.name().to_owned();
                        chain.push(pname);
                        root = Some(previous);
                        at = previous;
                    }
                    let root_info = root
                        .map(|root| {
                            // SAFETY: 候选存活。
                            let header = unsafe { candidates[root].as_ref() };
                            let pty = header.ty();
                            format!(
                                "{:p}:{}:rc={}",
                                candidates[root].as_ptr(),
                                unsafe { pty.as_ref() }.name(),
                                header.refcount()
                            )
                        })
                        .unwrap_or_else(|| "none".to_owned());
                    let mut root_referrers: Vec<String> = Vec::new();
                    if let Some(root) = root {
                        let root_address = candidates[root].as_ptr() as usize;
                        // **先扫 live 表**（含未跟踪对象 ✓）：root 的持有者可能不在 gc 候选里
                        // （round 121 实测：类字典 rc=1、gc 候选里没有引用者 ⇒ 持有者在 live 但未跟踪）。
                        for address in self.live_addresses() {
                            if address == root_address {
                                continue;
                            }
                            // SAFETY: live 表里登记的都是本实例的存活对象头。
                            let header = unsafe {
                                NonNull::new_unchecked(address as *mut Header)
                            };
                            for child in self.children_of(header) {
                                if child as usize == root_address {
                                    let referrer_type = unsafe { header.as_ref() }.ty();
                                    root_referrers.push(format!(
                                        "live:{address:#x}:{}",
                                        unsafe { referrer_type.as_ref() }.name()
                                    ));
                                }
                            }
                        }
                        for referrer in self.gc_headers() {
                            for child in self.children_of(referrer) {
                                if child as usize == root_address {
                                    let referrer_type = unsafe { referrer.as_ref() }.ty();
                                    let referrer_name =
                                        unsafe { referrer_type.as_ref() }.name().to_owned();
                                    if referrer_name == "cell" {
                                        let cell = unsafe {
                                            &*referrer.as_ptr().cast::<crate::cell::CellObject>()
                                        };
                                        let value_info = cell
                                            .value()
                                            .map(|value| {
                                                let vty = unsafe { value.as_ref() }.ty();
                                                format!(
                                                    "{:p}:{}",
                                                    value.as_ptr(),
                                                    unsafe { vty.as_ref() }.name()
                                                )
                                            })
                                            .unwrap_or_else(|| "none".to_owned());
                                        root_referrers.push(format!(
                                            "{:p}:cell(value={value_info})",
                                            referrer.as_ptr()
                                        ));
                                    } else {
                                        root_referrers.push(format!(
                                            "{:p}:{referrer_name}",
                                            referrer.as_ptr()
                                        ));
                                    }
                                }
                            }
                        }
                    }
                    let root_is_some_type_dict = root.map(|root| {
                        let root_address = candidates[root].as_ptr() as usize;
                        self.user_type_headers()
                            .into_iter()
                            .find(|user_ty| {
                                // SAFETY: 名单里类型存活。
                                unsafe { &*user_ty.as_ptr().cast::<crate::TypeObject>() }
                                    .dict()
                                    .is_some_and(|dict| dict.as_ptr() as usize == root_address)
                            })
                            .map(|user_ty| {
                                // SAFETY: 同上。
                                let user_name = unsafe {
                                    &*user_ty.as_ptr().cast::<crate::TypeObject>()
                                }
                                .name()
                                .to_owned();
                                format!("{user_name}:{:p}", user_ty.as_ptr())
                            })
                    });
                    // **实例的类字典 vs root**（round 122 诊断）：直接对比"实例的类型的 dict 指针"与 root 指针。
                    let owner_type_dict = {
                        // SAFETY: 候选存活。
                        let owner_ty = unsafe { candidate.as_ref() }.ty();
                        // SAFETY: 类型由注册表持有。
                        unsafe { &*owner_ty.as_ptr().cast::<crate::TypeObject>() }
                            .dict()
                            .map(|dict| dict.as_ptr() as usize)
                    };
                    let root_address_for_cmp =
                        root.map(|root| candidates[root].as_ptr() as usize);
                    eprintln!(
                        "[mark] {name} owner_type_dict={:x?} root={:x?} same={}",
                        owner_type_dict,
                        root_address_for_cmp,
                        owner_type_dict == root_address_for_cmp
                    );
                    let root_keys = root
                        .map(|root| {
                            self.dict_entries(candidates[root])
                                .map(|entries| {
                                    entries
                                        .iter()
                                        .take(8)
                                        .map(|(key, _)| {
                                            self.text_of(*key)
                                                .map(|text| text.to_owned())
                                                .unwrap_or_else(|| "<?>".to_owned())
                                        })
                                        .collect::<Vec<String>>()
                                })
                                .unwrap_or_default()
                        })
                        .unwrap_or_default();
                    eprintln!(
                        "[mark] {name} at {candidate:p} external={} rc={} chain={chain:?} root={root_info} \
                         root_referrers=[{}] root_type_dict_of={root_is_some_type_dict:?} \
                         root_keys={root_keys:?}",
                        external[position],
                        unsafe { candidate.as_ref() }.refcount(),
                        root_referrers.join(",")
                    );
                    let _ = ();
                }
            }
        }
        candidates
            .iter()
            .zip(marked)
            .filter(|(_, reached)| !*reached)
            .map(|(candidate, _)| candidate.as_ptr() as usize)
            .collect()
    }

    /// **孤儿用户类回收**（round 99）：参照里类型是 GC 对象 ✓；本层**不移动/不释放类型 Box**
    /// （`alloc_type_raw` 用 `Box::leak` 分配、而用户类类型的 `dealloc` 槽是
    /// `AttributeObject::slots()` 那一份（布局不同构）⇒ 真释放会 `free(): invalid pointer` ✗），
    /// 改为**保守判定 + 摘注册表 + 清字典**：
    ///
    /// - 孤儿判据（全部成立）：`rc == 1`（只剩 `types` 注册表那份）；**没有其它类型**以它为
    ///   bases／mro／元类（裸指针 ✓）；动态可达性判它**不可达**；它的**所有活实例**也不可达；
    /// - 动作：先给活实例跑终结器（清字典后 `__del__` 就找不到了 ✓），再摘 `types`／`user_types`／
    ///   按地址索引的缓存、弱引用失效、清类型字典／bases／mro ⇒ 环由**普通引用计数**级联释放 ✓；
    ///   类型对象本体留着（裸 `ty` 指针仍有效 ✓，Box 内存如实泄漏 ✓）。
    pub(crate) fn reclaim_orphan_user_types(&self) {
        let user_types = self.user_type_headers();
        if user_types.is_empty() {
            return;
        }
        // **早退**（round 110）：没有任何 `rc==1` 的用户类型 ⇒ 不可能有孤儿，别做全堆标记 ✓。
        // **诊断模式不早退**（round 119）：`PYAWA_ORPHAN_DEBUG=1` 时照常全扫，便于反查引用者 ✓。
        if !crate::diag::flag_site!("PYAWA_ORPHAN_DEBUG")
            && !user_types.iter().any(|ty| {
                // SAFETY: 名单里的类型都存活。
                unsafe { ty.as_ref() }.refcount() == 1
            })
        {
            return;
        }
        // ① 其它类型以裸指针引用（bases／mro／元类）——跳过"自己 MRO 里的自己" ✓。
        let registry = self.types.borrow().clone();
        let mut referenced_by_types: std::collections::HashSet<usize> = std::collections::HashSet::new();
        for type_ptr in &registry {
            // SAFETY: 注册表里的类型都存活。
            let type_object = unsafe { &*type_ptr.as_ptr() };
            let own_address = type_ptr.as_ptr() as usize;
            for base in type_object.bases() {
                let base_address = base.as_ptr() as usize;
                if base_address != own_address {
                    referenced_by_types.insert(base_address);
                }
            }
            for entry in type_object.mro() {
                let entry_address = entry.as_ptr() as usize;
                if entry_address != own_address {
                    referenced_by_types.insert(entry_address);
                }
            }
            // SAFETY: 同上（类型对象的头部 `ty` 是元类）。
            let header_ref = unsafe { &*type_ptr.as_ptr().cast::<Header>() };
            let metaclass_address = header_ref.ty().as_ptr() as usize;
            if metaclass_address != own_address {
                referenced_by_types.insert(metaclass_address);
            }
        }
        // ② 动态可达性（含用户类型节点）。
        let unreachable = self.find_unreachable_dynamic_user_types();
        // ③ 收集孤儿。
        let mut orphans: Vec<NonNull<Header>> = Vec::new();
        for ty in &user_types {
            let address = ty.as_ptr() as usize;
            // SAFETY: 名单里的类型都存活。
            let header = unsafe { ty.as_ref() };
            let reachable = unreachable.contains(&address);
            if crate::diag::flag_site!("PYAWA_ORPHAN_DEBUG") {
                // SAFETY: ty 存活。
                let name = unsafe { &*ty.as_ptr().cast::<crate::TypeObject>() }.name();
                eprintln!(
                    "[orphan-scan] {name} rc={} raw={} attr_unreach={} ptr={address:#x}",
                    header.refcount(),
                    referenced_by_types.contains(&address),
                    !reachable
                );
                eprintln!(
                    "[orphan-scan] {name} registered_instances={} dict={:p}",
                    self.user_instances_of(*ty).len(),
                    unsafe { &*ty.as_ptr().cast::<crate::TypeObject>() }
                        .dict()
                        .map(|dict| dict.as_ptr())
                        .unwrap_or(core::ptr::null_mut())
                );
                if header.refcount() != 1 || !reachable {
                    // **反查"谁引用它"**（round 119 诊断）：扫全部 gc 候选的 children ＋ 其它类型的字典。
                    let mut referrers: Vec<String> = Vec::new();
                    for candidate in self.gc_headers() {
                        for child in self.children_of(candidate) {
                            if child as usize == address {
                                // SAFETY: 候选存活。
                                let referrer_ty = unsafe { candidate.as_ref() }.ty();
                                let referrer_name = unsafe { referrer_ty.as_ref() }.name().to_owned();
                                if referrer_name == "frame" {
                                    // SAFETY: 候选存活；帧的 code 由帧持有。
                                    let frame = unsafe {
                                        &*candidate.as_ptr().cast::<crate::Frame>()
                                    };
                                    let code_name = frame
                                        .code()
                                        .map(|code| {
                                            unsafe { code.cast::<crate::CodeObject>().as_ref() }
                                                .name()
                                                .to_owned()
                                        })
                                        .unwrap_or_else(|| "?".to_owned());
                                    referrers.push(format!(
                                        "{:p}:frame({code_name})",
                                        candidate.as_ptr()
                                    ));
                                } else {
                                    referrers.push(format!(
                                        "{:p}:{referrer_name}",
                                        candidate.as_ptr()
                                    ));
                                }
                            }
                        }
                    }
                    for other in self.user_type_headers() {
                        if other.as_ptr() as usize == address {
                            continue;
                        }
                        // SAFETY: 名单里类型存活。
                        let type_object = unsafe { &*other.as_ptr().cast::<crate::TypeObject>() };
                        let mut children: Vec<*mut Header> = Vec::new();
                        if let Some(dict) = type_object.dict() {
                            children.push(dict.as_ptr() as *mut Header);
                        }
                        for base in type_object.bases() {
                            children.push(base.as_ptr() as *mut Header);
                        }
                        for entry in type_object.mro() {
                            children.push(entry.as_ptr() as *mut Header);
                        }
                        if children.iter().any(|child| *child as usize == address) {
                            referrers.push(format!("type:{:p}", other.as_ptr()));
                        }
                    }
                    eprintln!(
                        "[orphan-referrers] {name} rc={} addr={address:#x} referrers=[{}]",
                        header.refcount(),
                        referrers.join(",")
                    );
                }
            }
            if referenced_by_types.contains(&address) {
                continue;
            }
            if !unreachable.contains(&address) {
                // **诊断（round 119，`PYAWA_ORPHAN_DEBUG=1`）**：类被判"可达"时，反查**谁引用它**
                // （扫全部 gc 候选的 children ＋ 其它类型的字典），把"多余那份引用的持有者"点出来 ✓。
                if crate::diag::flag_site!("PYAWA_ORPHAN_DEBUG") {
                    let mut referrers: Vec<String> = Vec::new();
                    for candidate in self.gc_headers() {
                        for child in self.children_of(candidate) {
                            if child as usize == address {
                                // SAFETY: 候选存活。
                                let referrer_ty = unsafe { candidate.as_ref() }.ty();
                                referrers.push(format!(
                                    "{:p}:{}",
                                    candidate.as_ptr(),
                                    unsafe { referrer_ty.as_ref() }.name()
                                ));
                            }
                        }
                    }
                    for other in self.user_type_headers() {
                        if other.as_ptr() as usize == address {
                            continue;
                        }
                        // SAFETY: 名单里类型存活。
                        let type_object = unsafe { &*other.as_ptr().cast::<crate::TypeObject>() };
                        let mut children: Vec<*mut Header> = Vec::new();
                        if let Some(dict) = type_object.dict() {
                            children.push(dict.as_ptr() as *mut Header);
                        }
                        for base in type_object.bases() {
                            children.push(base.as_ptr() as *mut Header);
                        }
                        for entry in type_object.mro() {
                            children.push(entry.as_ptr() as *mut Header);
                        }
                        if children.iter().any(|child| *child as usize == address) {
                            referrers.push(format!("type:{:p}", other.as_ptr()));
                        }
                    }
                    // SAFETY: ty 存活。
                    let name = unsafe { &*ty.as_ptr().cast::<crate::TypeObject>() }.name();
                    eprintln!(
                        "[orphan-referrers] {name} rc={} addr={address:#x} referrers=[{}]",
                        header.refcount(),
                        referrers.join(",")
                    );
                }
                continue;
            }
            // **活实例枚举走登记表**（round 119）：不再只扫 `gc_headers` ✗（会漏非跟踪布局的实例 ⇒
            // round 118 的"判据空过"✗）。登记表里的实例若**不在动态不可达集合**里（含"根本没被跟踪、
            // 无法证明不可达"的情形 ✓）⇒ 保守判"可能还活着"，**不回收该类型** ✓。
            let mut all_instances_unreachable = true;
            for instance in self.user_instances_of(*ty) {
                let instance_address = instance.as_ptr() as usize;
                // SAFETY: 登记表里的实例按"活"登记（释放时注销 ✓）。
                let instance_header = unsafe { instance.as_ref() };
                let tracked = instance_header.has_flag(flags::GC_TRACKED);
                let in_unreachable = unreachable.contains(&instance_address);
                if crate::diag::flag_site!("PYAWA_ORPHAN_DEBUG") {
                    eprintln!(
                        "[orphan-instance] ty={:p} inst={instance_address:#x} rc={} tracked={}                          in_unreachable={in_unreachable}",
                        ty.as_ptr(),
                        instance_header.refcount(),
                        tracked
                    );
                }
                if !in_unreachable {
                    all_instances_unreachable = false;
                    break;
                }
            }
            if crate::diag::flag_site!("PYAWA_ORPHAN_DEBUG") {
                // SAFETY: ty 存活。
                let name = unsafe { &*ty.as_ptr().cast::<crate::TypeObject>() }.name();
                eprintln!(
                    "[orphan] {name} rc={} raw={} attr_unreach={} inst_ok={}",
                    header.refcount(),
                    referenced_by_types.contains(&address),
                    unreachable.contains(&address),
                    all_instances_unreachable
                );
            }
            if all_instances_unreachable {
                orphans.push(*ty);
            }
        }
        // ④ 回收：先终结活实例，再摘注册表/缓存、清字典。
        for ty in orphans {
            let address = ty.as_ptr() as usize;
            if crate::diag::flag_site!("PYAWA_ORPHAN_DEBUG") {
                // SAFETY: ty 存活。
                let name = unsafe { &*ty.as_ptr().cast::<crate::TypeObject>() }.name();
                eprintln!("[orphan-reclaim] {name} ptr={address:#x}");
            }
            // SAFETY: 名单里的类型都存活。
            let type_object = unsafe { &*ty.as_ptr().cast::<crate::TypeObject>() };
            // **先给活实例跑终结器**（清字典后 `__del__` 就从 MRO 上消失了 ✗）；实例清单取**登记表** ✓。
            let instances: Vec<NonNull<Header>> = self.user_instances_of(ty);
            if !instances.is_empty() {
                if let Some(finalize) = type_object.slots().finalize {
                    for instance in instances {
                        // SAFETY: instance 存活。
                        let instance_ref = unsafe { instance.as_ref() };
                        if !instance_ref.has_flag(flags::FINALIZING) {
                            instance_ref.set_flag(flags::FINALIZING);
                            // SAFETY: 槽位契约（instance 是本实例的存活对象）。
                            unsafe { finalize(instance.as_ptr(), self) };
                        }
                    }
                }
            }
            // **摘注册表 + 登记 retired**（round 130）：registration 摘掉可以避免"僵尸类"占着名字
            // （round 129 保留注册表的隐患 ✓）；同时把地址记进 `retired_types` ⇒ `assert_live` 认得它 ⇒
            // 仍在别处的计数引用将来释放它时不会被当野指针 ✓（类型本体 Box::leak 保留、裸 `ty` 指针有效 ✓；
            // 注册表那份引用如实泄漏 ⇒ rc 不会再降到 0，不会 invalid-free ✓）。
            self.types
                .borrow_mut()
                .retain(|entry| entry.as_ptr() as usize != address);
            // **名字索引同步摘掉**（round 142）：否则 `type_named` 会返回已退休的类型 ✗。
            self.types_by_name.borrow_mut().retain(|_, entry| entry.as_ptr() as usize != address);
            self.user_types
                .borrow_mut()
                .retain(|entry| entry.as_ptr() != ty.as_ptr());
            self.user_type_set.borrow_mut().remove(&address);
            self.retired_types.borrow_mut().insert(address);
            self.user_instances.borrow_mut().remove(&address);
            let removed: Vec<NonNull<Header>> = {
                let mut cache = self.type_dunders.borrow_mut();
                let keys: Vec<(usize, &'static str)> = cache
                    .keys()
                    .filter(|(key, _)| *key == address)
                    .cloned()
                    .collect();
                keys.into_iter()
                    .filter_map(|key| cache.remove(&key))
                    .collect()
            };
            for value in removed {
                // SAFETY: 缓存交出的引用归调用方。
                unsafe { self.release_object(value.as_ptr()) };
            }
            self.isinstance_cache
                .borrow_mut()
                .retain(|(left, right, _), _| *left != address && *right != address);
            self.type_text_signatures.borrow_mut().remove(&address);
            self.mappingproxy_sources
                .borrow_mut()
                .retain(|_, value| value.as_ptr() as usize != address);
            let callbacks = self.take_weakref_callbacks(ty);
            self.queue_weakref_callbacks(callbacks);
            self.forget_weakref_object(ty);
            if let Some(dict) = type_object.dict() {
                type_object.set_dict(None);
                // SAFETY: 这份引用由类型对象持有。
                unsafe { self.release_object(dict.as_ptr()) };
            }
            type_object.bases.borrow_mut().clear();
            type_object.mro.borrow_mut().clear();
        }
    }

    /// 按 `traverse` 槽位取一个对象的直接引用（**OM-12**／**OM-29**／**OM-36**）。
    /// **图外持有者扫描**（round 170 诊断，`PYAWA_GC_HOLDER_DEBUG=1`）：给定一个"根"对象地址，
    /// 扫 `Instance` 的**非 GC 字段**（`exception_state`／`pending_exception`／`gc_frozen`／
    /// `weakrefs` 注册表／`types`／`user_types`／`retired_types`）里有没有它 ⇒ 命中就说明
    /// 这个对象被"GC 图之外的引擎结构"强引用（那才是"rc>0 却找不到候选父"的来源 ✓）。
    pub(crate) fn  instance_name_is_exception(&self, ty: &crate::TypeObject) -> bool {
        let base = match self.hot_type(HotId::BaseException) {
            Some(base) => base,
            None => return false,
        };
        let mut current = Some(ty as *const crate::TypeObject);
        while let Some(pointer) = current {
            // SAFETY: 类型由注册表／基类持有。
            let object = unsafe { &*pointer };
            if std::ptr::eq(object, unsafe { base.as_ref() }) {
                return true;
            }
            current = object
                .bases()
                .first()
                .copied()
                .map(|base| base.as_ptr() as *const crate::TypeObject);
        }
        false
    }

    pub(crate) fn debug_holder_of(&self, pointer: usize) -> Vec<&'static str> {
        let mut hits = Vec::new();
        if self
            .exception_state
            .borrow()
            .iter()
            .any(|value| value.as_ptr() as usize == pointer)
        {
            hits.push("exception_state");
        }
        if self
            .pending_exception()
            .is_some_and(|value| value.as_ptr() as usize == pointer)
        {
            hits.push("pending_exception");
        }
        if self.gc_frozen.borrow().contains(&pointer) {
            hits.push("gc_frozen");
        }
        for holders in self.weakrefs.borrow().values() {
            if holders.iter().any(|value| value.as_ptr() as usize == pointer) {
                hits.push("weakrefs-registry");
                break;
            }
        }
        if self
            .user_types
            .borrow()
            .iter()
            .any(|value| value.as_ptr() as usize == pointer)
        {
            hits.push("user_types");
        }
        if self
            .types
            .borrow()
            .iter()
            .any(|value| value.as_ptr() as usize == pointer)
        {
            hits.push("types");
        }
        if self.retired_types.borrow().contains(&pointer) {
            hits.push("retired_types");
        }
        // **其余可能"持有但不计入候选边"的实例字段**（round 190 诊断）：全局 trace/profile、
        // 模块表、待处理栈、元组复用池 ✓。
        for (label, hit) in [
            (
                "global_trace",
                self.global_trace
                    .borrow()
                    .is_some_and(|value| value.as_ptr() as usize == pointer),
            ),
            (
                "global_profile",
                self.global_profile
                    .borrow()
                    .is_some_and(|value| value.as_ptr() as usize == pointer),
            ),
            (
                "modules",
                self.modules
                    .borrow()
                    .is_some_and(|value| value.as_ptr() as usize == pointer),
            ),
            (
                "pending",
                self.pending
                    .borrow()
                    .iter()
                    .any(|value| value.as_ptr() as usize == pointer),
            ),
            (
                "tuple_pool",
                self.tuple_pool
                    .borrow()
                    .iter()
                    .any(|value| value.as_ptr() as usize == pointer),
            ),
        ] {
            if hit {
                hits.push(label);
            }
        }
        hits
    }

    pub(crate) fn children_of(&self, header: NonNull<Header>) -> Vec<*mut Header> {
        let ty = unsafe { header.as_ref() }.ty();
        let mut children = Vec::new();
        // **OM-14**／**OM-36**：另行挂载的实例字典也算本对象的直接引用（漏报会永久泄漏）
        if let Some(mapping) = unsafe { header.as_ref() }.instance_dict() {
            children.push(mapping.as_ptr());
        }
        if let Some(traverse) = unsafe { ty.as_ref() }.slots.traverse {
            // SAFETY: header 是本实例的存活对象；回调只收集指针，不做解引用。
            unsafe { traverse(header.as_ptr(), &mut |child| children.push(child)) };
        }
        children
    }

    /// 回收链表上的全部对象（**OM-25**：只有 `GC_TRACKED` 入链）。
    pub(crate) fn gc_headers(&self) -> Vec<NonNull<Header>> {
        let mut result = Vec::with_capacity(self.gc_count.get());
        let mut cursor = self.gc_head.get();
        while !cursor.is_null() {
            // SAFETY: 链上的指针都由本实例分配且尚未释放。
            result.push(unsafe { NonNull::new_unchecked(cursor) });
            cursor = unsafe { (*cursor).gc_next() };
        }
        result
    }

    /// **年轻段候选**（round 157）：从链头走到"上次回收记下的边界"为止 ✓（链新对象压头 ✓）。
    /// 边界指针只用于**比较**（可能已被全量回收释放 ⇒ 绝不解引用 ✓）；失配时退化成"整链年轻" ✓（安全）。
    pub(crate) fn gc_headers_young(&self) -> Vec<NonNull<Header>> {
        let mark = self.gc_young_mark.get();
        let mut result = Vec::new();
        let mut cursor = self.gc_head.get();
        while !cursor.is_null() && cursor != mark {
            // SAFETY: 链上的指针都由本实例分配且尚未释放。
            result.push(unsafe { NonNull::new_unchecked(cursor) });
            cursor = unsafe { (*cursor).gc_next() };
        }
        result
    }

    pub(crate) fn link_gc(&self, header: NonNull<Header>) {
        let head = self.gc_head.get();
        // SAFETY: header 刚分配；head 若非空则它是链上存活对象。
        unsafe {
            header.as_ref().set_gc_prev(ptr::null_mut());
            header.as_ref().set_gc_next(head);
            if !head.is_null() {
                (*head).set_gc_prev(header.as_ptr());
            }
        }
        self.gc_head.set(header.as_ptr());
        self.gc_count.set(self.gc_count.get() + 1);
    }

    pub(crate) fn unlink_gc(&self, header: NonNull<Header>) {
        // SAFETY: header 在本实例的回收链表上。
        let (prev, next) = unsafe {
            let header_ref = header.as_ref();
            (header_ref.gc_prev(), header_ref.gc_next())
        };
        if prev.is_null() {
            self.gc_head.set(next);
        } else {
            // SAFETY: prev 是链上存活对象。
            unsafe { (*prev).set_gc_next(next) };
        }
        if !next.is_null() {
            // SAFETY: next 是链上存活对象。
            unsafe { (*next).set_gc_prev(prev) };
        }
        // SAFETY: 同上。
        unsafe {
            header.as_ref().set_gc_prev(ptr::null_mut());
            header.as_ref().set_gc_next(ptr::null_mut());
        }
        self.gc_count.set(self.gc_count.get() - 1);
    }

}
