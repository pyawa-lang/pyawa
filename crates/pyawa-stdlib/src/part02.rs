// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// loader 的 `exec_module`：把源码装进 `_bootstrap` 给的那个模块的名字空间 ✓（`IM-31` 的 loader 半 ✓）。
pub(crate) fn loader_exec(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    args: &[core::ptr::NonNull<pyawa_core::Header>],
    kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    // **`exec_module(module)` 的实参**：importlib 可能把模块按**位置**交（`exec_module(self, module)` ✓）
    // 也可能按**关键字** `module=` 交（`_bootstrap` 的 `_load_unlocked` 两种写法都有 ✓）——
    // 先前只认位置实参 ✗ ⇒ 拿到 `None`/错对象 ⇒ 模块体**静默不执行** ✗（round 102 实测：
    // fresh 导入的 `xml.etree.ElementTree` 只剩 4 个 importlib 属性、`register_namespace` 全缺 ✓）。
    let module = args
        .first()
        .copied()
        .or_else(|| {
            kwargs.iter().find_map(|(key, value)| {
                instance
                    .text_of(*key)
                    .filter(|text| *text == "module")
                    .map(|_| *value)
            })
        });
    let Some(module) = module else {
        return Ok(instance.retain(instance.singletons().none()));
    };
    let Some(namespace) = pyawa_core::mounted_instance_dict(instance, module) else {
        return Err(instance.raise_builtin_error(
            "ImportError",
            "exec_module：模块对象没有命名空间字典",
        ));
    };
    let Some(name) = instance
        .dict_get(namespace, "__name__")
        .and_then(|object| instance.text_of(object))
        .map(|text| text.to_owned())
    else {
        return Err(instance.raise_builtin_error(
            "ImportError",
            "exec_module：模块没有 __name__",
        ));
    };
    if std::env::var_os("PYAWA_IMPORT_DEBUG").is_some() {
        eprintln!("[loader_exec] name={name}");
    }
    if !pyawa_core::executor::import::exec_module_into_namespace(instance, &name, namespace)? {
        return Err(instance.raise_builtin_error(
            "ImportError",
            &format!("exec_module：找不到模块 {name} 的源码"),
        ));
    }
    Ok(instance.retain(instance.singletons().none()))
}

/// finder 的 `find_spec`：**只定位** ✓（`IM-31` 的 finder 半 ✓ —— 第 216／217 轮证明：把"装"放进来
/// 会让嵌套导入**重入**导入机制 ✗），命中就给 spec ✓，否则 `None` ✓。
pub(crate) fn finder_find_spec(
    instance: &pyawa_core::Instance,
    _bound: Option<core::ptr::NonNull<pyawa_core::Header>>,
    args: &[core::ptr::NonNull<pyawa_core::Header>],
    _kwargs: &[(core::ptr::NonNull<pyawa_core::Header>, core::ptr::NonNull<pyawa_core::Header>)],
) -> Result<core::ptr::NonNull<pyawa_core::Header>, pyawa_core::ExecError> {
    let none = instance.retain(instance.singletons().none());
    let Some(name) = args.first().and_then(|object| instance.text_of(*object)).map(|t| t.to_owned())
    else {
        return Ok(none);
    };
    // **`path` 实参（父包的 `__path__`）**（round 102 重新接线）：Python importlib 对**子模块**会把
    // 父包的 `__path__` 交进来 ✓ —— 有它就在里面找 ✓；没有就回退 `sys.path` 的顶层定位 ✓。
    //
    // round 99 曾因语料 `test.typinganndata.partialexecution` 出新差异而撤回 ✗；round 100 定位到
    // 那是**模块 `__package__` 口径错**（包给了父包名 ✗）造成的 —— 口径已修（`import.rs`）⇒
    // 本能力重新接线 ✓（并由 conformance 全量对拍复核 ✓）。
    let search_paths: Option<Vec<String>> = args
        .get(1)
        .copied()
        .and_then(|path| instance.list_items(path))
        .map(|items| {
            items
                .iter()
                .filter_map(|entry| instance.text_of(*entry).map(|text| text.to_owned()))
                .collect()
        });
    let located = match &search_paths {
        Some(paths) if !paths.is_empty() => {
            pyawa_core::executor::import::locate_in_paths(instance, &name, paths)
        }
        _ => {
            if pyawa_core::executor::import::can_locate_through_bridge(instance, &name) {
                Some((false, String::new()))
            } else {
                None
            }
        }
    };
    let Some((is_package, package_directory)) = located else {
        return Ok(none);
    };
    let Some(spec) = module_like(instance, "spec") else {
        return Ok(none);
    };
    set_field(instance, spec, "name", instance.new_str(&name));
    set_field(instance, spec, "origin", instance.new_str(&name));
    set_field(instance, spec, "has_location", instance.retain(instance.singletons().boolean(false)));
    // **Python 层 `importlib._bootstrap` 要的 spec 形状** ✓（task-11）：`_init_module_attrs`
    // **无条件读** `spec.submodule_search_locations`（`Lib/importlib/_bootstrap.py:750`／`786`）
    // 与 `spec.parent`（`:776`）⇒ 缺一个就是 `AttributeError: 'module' object has no attribute …`
    // ✗ ⇒ 经 `importlib.import_module` 的**任何**导入都崩 ✗（纯 `import` 语句走核心 Rust 路径、
    // 不读这个 spec ⇒ 先前没露 ✓，但 `sysconfig`／`test.support` 走 Python 层 importlib ✓）。
    // 本桥**只定位顶层文件模块**（不是包）⇒ `submodule_search_locations` 如实给 `None`；
    // 顶层名字没有点分 ⇒ `parent` 是空串。`_uninitialized_submodules` 是
    // `_find_and_load_unlocked` 给**父包**做的循环导入簿记（`:_bootstrap.py:1340`）——顶层用不到，
    // 但补空表更稳 ✓（`_load_unlocked` 会往 spec 上写 `_initializing`，属性可写 ✓）。
    let locations = if is_package {
        let entry = instance.new_str(&package_directory);
        instance.new_list(vec![entry])
    } else {
        instance.retain(instance.singletons().none())
    };
    set_field(instance, spec, "submodule_search_locations", locations);
    set_field(instance, spec, "parent", instance.new_str(""));
    set_field(instance, spec, "_uninitialized_submodules", instance.new_list(Vec::new()));
    if let Some(loader) = module_like(instance, "loader") {
        set_field(instance, loader, "create_module", native_fn(instance, "create_module", loader_create));
        set_field(instance, loader, "exec_module", native_fn(instance, "exec_module", loader_exec));
        set_field(instance, spec, "loader", loader);
    }
    Ok(spec)
}

/// 把 finder 挂进 `sys.meta_path` ✓ —— **必须在 `sys` 模块建好之后**调用 ✓（第 230 轮实测的挂载点 ✓）。
pub fn install_meta_path(instance: &pyawa_core::Instance) {
    let Some(modules) = instance.modules() else { return };
    let Some(sys_object) = instance.dict_get(modules, "sys") else { return };
    let Some(namespace) = pyawa_core::mounted_instance_dict(instance, sys_object) else { return };
    let Some(finder) = module_like(instance, "finder") else { return };
    set_field(instance, finder, "find_spec", native_fn(instance, "find_spec", finder_find_spec));
    let meta_path = instance.new_list(vec![finder]);
    instance.dict_set(namespace, "meta_path", meta_path);
}

pub fn set_module_search_path(instance: &pyawa_core::Instance, directories: &[String]) {
    let Some(modules) = instance.modules() else {
        return;
    };
    let Some(sys_object) = instance.dict_get(modules, "sys") else {
        return;
    };
    let Some(namespace) = pyawa_core::mounted_instance_dict(instance, sys_object) else {
        return;
    };
    sys_module::set_path(instance, namespace, directories);
}

/// **宿主路径 ⇒ `sys.path` 里的 guest 名**（`PLAN §12.20` W5）。
///
/// `sys.path` 放的是 **guest 名**（VM 的 `resolve_path` 按 guest 空间解释它，再由 fs provider
/// 映射回宿主；见 `pyawa-runtime` 的 `fs_windows` 模块文档）。Linux 上宿主绝对路径本来就以 `/`
/// 开头 ⇒ **逐字节不变**；Windows 上宿主路径形如 `D:\a\b`（不是 guest 绝对名）⇒ 先转成
/// `/D:/a/b`（`D:\` ⇒ `/D:/`），否则 import 会拿它当相对名、从 cwd 拼出**不存在**的路径。
///
/// 相对路径按**宿主 cwd** 绝对化后再转（安装发生在脚本执行前，guest cwd 初值就取自宿主 cwd，
/// 两者同源）；宿主 cwd 取不到 ⇒ 原样转（如实：尽力而为，不伪造）。
#[cfg(not(windows))]
pub fn guest_path_for_sys_path(host: &std::path::Path) -> String {
    host.to_string_lossy().into_owned()
}

/// Windows 版：见上一条（`D:\a\b` ⇒ `/D:/a/b`）。
#[cfg(windows)]
pub fn guest_path_for_sys_path(host: &std::path::Path) -> String {
    // 相对路径先按宿主 cwd 绝对化：`foo` ⇒ `C:\cwd\foo` ⇒ `/C:/cwd/foo`。
    let absolute;
    let host = if host.is_absolute() {
        host
    } else {
        match std::env::current_dir() {
            Ok(cwd) => {
                absolute = cwd.join(host);
                &absolute
            }
            Err(_) => host,
        }
    };
    // guest 空间统一 `/`（`fs_windows` 对 `\` 也等价归一；这里先转好，`sys.path` 里是规范形）。
    let unified = host.to_string_lossy().replace('\\', "/");
    if unified.starts_with('/') {
        // 已是 guest 形态（含根相对 `\foo` ⇒ `/foo`）：原样。
        unified
    } else {
        // `D:/a/b` ⇒ `/D:/a/b`；空串 ⇒ `/`（guest 根）。
        format!("/{unified}")
    }
}

/// **组合根装配**（`CM-14`）：把**内建名字空间**与 `sys`（含 `stdout`／`stderr`）装进实例 ✓。
///
/// `print` 的目的地就是这里的那个 `sys.stdout` 对象 ✓ —— `CM-26` 的链路
/// `print ⇒ sys.stdout ⇒ _io ⇒ fs` ✓。**调用方是组合根**（CLI／语料 harness ✓）；
/// 本函数只做装配，不碰平台 ✓（`CX-4`）。
pub fn install(instance: &pyawa_core::Instance, program: &str, arguments: &[String]) {
    let builtins = builtins_module::build(instance);
    // **原生函数的来源模块**（task-6／缺口2）：`import builtins` 里的函数参照报 `builtins`
    // （`len.__module__ == "builtins"`）⇒ 在**装模块的集中路径**统一登记 ✓。
    instance.register_namespace_native_modules(builtins, "builtins");
    let sys = sys_module::build(instance);
    instance.register_namespace_native_modules(sys, "sys");
    let stdout = instance
        .dict_get(sys, "stdout")
        .expect("`sys.stdout` 由 `sys_module::build` 装好");
    let handle = instance.new_int(_io_module::STDOUT_HANDLE as i64);
    instance.dict_set(builtins, "__stdout__", stdout);
    instance.dict_set(builtins, "__stdout_handle__", handle);
    instance.set_builtins(Some(builtins));
    // `sys.path`：`site.py`（`IM-24`）还没接 ⇒ 组合根先把**脚本所在目录**放进去 ✓
    // （与参照实现的 `sys.path[0]` 同义 ✓；没有目录（如占位名）就留空表 ✓）。
    // **W5**：每一格都经 [`guest_path_for_sys_path`] 转成 guest 名（Linux 上不变；Windows 上
    // `D:\…` ⇒ `/D:/…`）—— `sys.path` 里必须是 guest 名，import 的 fs 解析才找得到。
    let mut path_entries: Vec<String> = Vec::new();
    if let Some(directory) = std::path::Path::new(program).parent() {
        if !directory.as_os_str().is_empty() {
            path_entries.push(guest_path_for_sys_path(directory));
        }
    }
    // **`PYTHONPATH`**（`P3-33`）：参照的 `sys.path` 次序是 `[脚本所在目录, PYTHONPATH 各项, Lib]`
    // ——这里插在**脚本目录之后、`Lib/` 之前** ✓。用 `std::env::split_paths` 按平台分隔符拆 ✓；
    // **整体空串 ⇒ 不加项** ✓；**空组件** ⇒ 参照取 **cwd 的绝对路径** ✓（实测：`PYTHONPATH=:x`
    // ⇒ `sys.path[1]` 是 cwd）。`std::env` 不违反 `CX-4`（`posix_module` 有先例 ✓）。
    // **W5**：三个来源（脚本目录／`PYTHONPATH` 每项（含空组件取 cwd 那条）／`Lib/`）全部经
    // [`guest_path_for_sys_path`] 转换（Windows 上宿主绝对路径不是 guest 绝对名）。
    if let Ok(pythonpath) = std::env::var("PYTHONPATH") {
        if !pythonpath.is_empty() {
            for component in std::env::split_paths(&pythonpath) {
                if component.as_os_str().is_empty() {
                    if let Ok(cwd) = std::env::current_dir() {
                        path_entries.push(guest_path_for_sys_path(&cwd));
                    }
                } else {
                    path_entries.push(guest_path_for_sys_path(&component));
                }
            }
        }
    }
    // **暂由组合根把 `Lib/` 放进 `sys.path`**（第 138 轮）——按 `IM-24`／`IM-26`（**A2**）这活
    // 最终归 `site.py` ✗，在它落地之前先由组合根代劳 ✓（与 `sys.path[0]` 同一条口径 ✓）。
    // 取可执行文件旁的 `Lib/`（仓库布局：`<root>/Lib` ✓）；不存在就**不放**（如实 ✓）。
    // **向上找**含 `Lib/os.py` 的目录（最多 4 级 ✓）——比硬编码层级稳 ✓；找不到就**不放**（如实 ✓）。
    let mut cursor = Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")));
    let mut lib_directory = None;
    for _ in 0..4 {
        let Some(directory) = cursor else { break };
        let candidate = directory.join("Lib");
        if candidate.join("os.py").is_file() {
            lib_directory = Some(candidate);
            break;
        }
        cursor = directory.parent();
    }
    if let Some(lib_directory) = lib_directory {
        path_entries.push(guest_path_for_sys_path(&lib_directory));
    }
    sys_module::set_path(instance, sys, &path_entries);
    // `sys.argv` 按**真实入口**改写 ✓（`["<程序名>", <参数>…]`）
    sys_module::set_argv(instance, sys, program, arguments);
    // **模块表**（`IM-`：`import` 查的就是它 ✓）——与 `sys.modules` 是**同一份 dict** ✓（一处真相）；
    // `sys` 先放进去（别的模块随各自落地再加 ✓）
    let modules = instance
        .dict_get(sys, "modules")
        .expect("`sys.modules` 由 `sys_module::build` 装好");
    // 模块表里要放**模块对象**（不是名字空间字典 ✗）：属性查找走 `mounted_instance_dict` ✓
    // `module` 在 `TS-41` 的探测表里 ✓，但引导期不一定要用到它（可能没登记）⇒ 缺就建 ✓
    let module_type = instance
        .type_named("module")
        .unwrap_or_else(|| instance.new_attribute_type("module"));
    let sys_object = instance
        .alloc(AttributeObject::new(
            module_type,
            core::cell::RefCell::new(Some(sys)),
        ))
        .into_raw()
        .cast::<pyawa_core::Header>();
    instance.dict_set(modules, "sys", sys_object);
    // **其余 Rust 侧模块**（第 134 轮）：它们都已实现 ✓，只是**没登记** ✗ ⇒ `import itertools`
    // 之类会掉进"按 sys.path 找不到" ✗。这里照 `sys` 那套包成模块对象放进模块表 ✓
    // （`sys.modules` 与模块表是**同一份** dict ✓ —— 一处真相 ✓）。
    // 注意：`errno` 的常量按 `CM-20` 由**宿主注入**（`install_errno` 另接 ✓），这里不碰 ✓。
    // **名字用各模块自己的 `NAME`** ✓（一处真相 ✓）——参照里 `_imp` 是这个名字 ✓
    //（`imp` 在 3.14 **已被移除** ✗，我先前硬编码 `imp` 当场被对拍抓住 ✓）。
    // **`errno`**（第 134 轮）：它的常量按 `CM-20` 由**宿主注入**到实例 ✓ ⇒ 从实例取整表 ✓
    //（`PLAN` §9.4 第 4 条点名它是"不依赖能力域的第一个 stdlib 模块" ✓，也是 M3 档位里的一个 ✓）。
    {
        let constants = instance.platform_constants();
        let namespace = errno_module::build(instance, &constants);
        instance.register_namespace_native_modules(namespace, errno_module::NAME);
        let module = instance
            .alloc(AttributeObject::new(
                module_type,
                core::cell::RefCell::new(Some(namespace)),
            ))
            .into_raw()
            .cast::<pyawa_core::Header>();
        instance.dict_set(modules, errno_module::NAME, module);
let namespace = _sre_module::build(instance);
        instance.register_namespace_native_modules(namespace, _sre_module::NAME);
        let module = instance
            .alloc(AttributeObject::new(
                module_type,
                core::cell::RefCell::new(Some(namespace)),
            ))
            .into_raw()
            .cast::<pyawa_core::Header>();
        instance.dict_set(modules, _sre_module::NAME, module);
    }
    // **`builtins` 模块** ✓（第 195 轮）：参照里它就是**内建命名空间本身** ✓
    //（`import builtins` 之后 `builtins.len is len` ✓）⇒ 这里**不另建 dict** ✓，直接把那份命名空间
    // 登记成一个模块 ✓。为什么单独写 ✓：其余模块用 `build` **新建** dict ✓，它不建 ✓。
    if let Some(namespace) = instance.builtins() {
        let module = instance
            .alloc(AttributeObject::new(
                module_type,
                core::cell::RefCell::new(Some(namespace)),
            ))
            .into_raw()
            .cast::<pyawa_core::Header>();
        instance.dict_set(modules, "builtins", module);
    }
    for (name, build) in module_builders() {
        let name = *name;
        let build = *build;

        let namespace = build(instance);
        // **原生函数的来源模块登记**（task-6／缺口2）——**唯一集中入口**：模块表里的每个模块
        // 建完名字空间后，把其中的 `builtin_function_or_method`（以及类型字典里的原生方法）
        // 按模块名登记进每实例旁表 ⇒ `__module__` 如实报告来源（`_csv.reader ⇒ "_csv"`、
        // `math.sqrt ⇒ "math"`）。未登记（内建命名空间／core 自造）默认仍是 `builtins`。
        instance.register_namespace_native_modules(namespace, name);
        let module = instance
            .alloc(AttributeObject::new(
                module_type,
                core::cell::RefCell::new(Some(namespace)),
            ))
            .into_raw()
            .cast::<pyawa_core::Header>();
        instance.dict_set(modules, name, module);
    }
    instance.set_modules(Some(modules));
    // `pyexpat` 的 `errors`／`model` 两个**模块对象**要挂回 `pyexpat` 命名空间
    //（`xml.parsers.expat` 的重导出用 `sys.modules[...] = model/errors`，必须是模块对象 ✓）。
    pyexpat_module::install_submodules(instance);
    install_meta_path(instance);

}
