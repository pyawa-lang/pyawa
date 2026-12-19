// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
/// **按字节码偏移的"安全形状"缓存**（`W3a` 起：属性；阶段 0 起：下标分派路线）。
///
/// 一张表按 `kind` 分用 —— 同一偏移只会属于一条指令，所以互不干扰，也不必为下标
/// 另开一个 `Vec`（第 339 轮的教训：往帧里塞新结构要按字节算）。
///
/// | `kind` | 含义 | 用到的字段 |
/// |---|---|---|
/// | 0 | 空 | — |
/// | 1 | `LOAD_ATTR` 的实例属性形状 | `mapping_address`／`mapping_version`／`position`（键位置） |
/// | 2 | `STORE_ATTR` 的实例属性形状 | 同上 |
/// | 3 | `LOAD_GLOBAL` 的全局映射位置 | 同上 |
/// | 6 | `BINARY_OP`／`NB_SUBSCR` 的下标读路线 | `position`（`SubscriptRoute::code`） |
/// | 7 | `STORE_SUBSCR` 的下标写路线 | `position`（`SubscriptRoute::code`） |
///
/// 4／5 **不在本表**：那是 `CodeObject` 的 `AttrInline`（`LOAD_NAME`／`STORE_NAME` 位置、
/// `LOAD_ATTR` 方法 IC）自己的编号，两张表按不同键分槽，别混着读。
///
/// 守卫统一是「类型指针 ＋ `Instance::type_version()`」——任何类字典**或实例字典**
/// 变更都会让版本前进，因此缓存只可能**多失效**，不会漏失效。
#[derive(Clone, Copy, Default)]
pub struct ShapeCacheEntry {
    /// 见类型文档的分用表。
    pub kind: u8,
    pub type_address: usize,
    /// 实例级全局类型版本（任何类型字典变更即失效）。
    pub type_version: u64,
    /// 实例字典地址／结构版本（仅 kind 1／2）。
    pub mapping_address: usize,
    pub mapping_version: u64,
    /// kind 1／2：实例字典里的键位置；kind 3／4：下标分派路线（`SubscriptRoute` 的 `u8`）。
    pub position: usize,
}

