// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 探测"这个名字在不在"（`hasattr` 的等价物）—— **只查模块命名空间** ✓。
///
/// **为什么不用 `attribute_lookup`**：它以 `Err(Raised)` 报"没有"，而 `raise_builtin` 会**写
/// `pending_exception`** ✗ ⇒ 拿它当探针会**污染异常状态**（`hasattr` 是只读的 ✓）。
pub(crate) fn module_has_name(instance: &Instance, module: NonNull<Header>, name: &str) -> bool {
    module_value(instance, module, name).is_some()
}

/// 从模块命名空间里读一个属性（读不到 ⇒ `None`）—— **只看"在不在"，不看类型** ✓
/// （`__path__` 是**列表** ✗ ⇒ 不能拿 [`module_text`] 当存在性判据 ✗）。
pub(crate) fn module_value(
    instance: &Instance,
    module: NonNull<Header>,
    name: &str,
) -> Option<NonNull<Header>> {
    let namespace = mounted_instance_dict(instance, module)?;
    // **只有真的是 `dict` 才能按 `DictObject` 取项** ✓（第 185 轮的教训同款 ✗）
    if !instance.hot_type_is(HotId::Dict, instance.type_of(namespace)) {
        return None;
    }
    // **哈希索引查**（round 250 性能，A2-5）：先前把 `entries()` 摊开线性找 ✗。
    instance.dict_get(namespace, name)
}

/// 从模块命名空间里读一个**字符串**属性（读不到 ⇒ `None`）。
pub fn module_text(instance: &Instance, module: NonNull<Header>, name: &str) -> Option<String> {
    module_value(instance, module, name)
        .and_then(|value| instance.text_of(value).map(str::to_owned))
}

/// 失败的子模块导入该不该**忽略** ✓（参照 `_handle_fromlist` 的向下兼容）。
///
/// 三条同时成立才忽略 ✓：① 是 `ModuleNotFoundError`；② 消息里的名字**就是** `from`；
/// ③ `sys.modules` 里**没留下**它（参照的 `sys.modules.get(from, _ERR_MSG) is _ERR_MSG` ——
/// 半截模块留在表里 ⇒ 那是"它存在但跑挂了" ✗，**必须**上抛 ✓）。
pub(crate) fn ignore_missing_submodule(
    instance: &Instance,
    modules: NonNull<Header>,
    from: &str,
    error: &ExecError,
) -> bool {
    let ExecError::Raised { exception } = error else {
        return false;
    };
    let exception = exception.get();
    if instance.type_name(instance.type_of(exception)) != "ModuleNotFoundError" {
        return false;
    }
    let expected = format!("No module named '{from}'");
    if instance.exception_message_of(exception).as_deref() != Some(expected.as_str()) {
        return false;
    }
    instance.dict_get(modules, from).is_none()
}
