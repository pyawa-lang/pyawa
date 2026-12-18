// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// **`os.terminal_size(sequence, /, **kwargs)`**（task-8；task-16 补 `sequence=` 关键字）：
/// `os.terminal_size` 的最小可用形态。
///
/// 动因 ✓：`Lib/shutil.py:1548`／`1554` 的 `get_terminal_size()` 在**没有终端**时用
/// `os.terminal_size(fallback)` 包回退值；`Lib/argparse.py:190` 读它的 `.columns` 定帮助宽度
/// ⇒ 缺这个类型，官方 `unittest.main()` 走 argparse 时就
/// `AttributeError: 'module' object has no attribute 'terminal_size'` ✗（P3-32 验收②的最后一格 ✓）。
///
/// **关键字口径** ✓（task-16，参照 3.14.4 实测；`MS-19`：合法 Python 不得被拒）：参照的
/// `structseq_new` 接受 `sequence=`（以及 `dict=` 这个名字）关键字 ⇒ 本层照做，不再"一律拒关键字"。
/// 位置与同名关键字同给、未知关键字、个数上限、缺参的**文案与优先级**都照实测（见函数内注释）。
///
/// **如实登记的偏差** ✗：参照里它是 **structseq**（`tuple` 子类，`len()`／下标／`== (80,24)`
/// 都成立）；本层用**属性命名空间**（`new_attribute_type` ＋ `AttributeObject`）⇒ 只有
/// `.columns`／`.lines` 两个点号属性，元组行为**未接线**（不阻塞 argparse／shutil 这条链 ✓；
/// 与 `os.stat_result` 的既有口径一致 ✓）。构造的序列只接 tuple 族／list 族（参照接任意序列，
/// 如 `'ab'` 按下标取字符——本条已登记，不在 task-16 的范围 ✓）。
pub(crate) fn terminal_size_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    // **参数解析照参照 3.14.4 逐条实测**（task-16；优先级就是下面的次序）：
    // ① 个数上限：有位置实参 ⇒ 按「位置＋关键字」总数报 `takes at most 2 arguments (N given)`；
    //    纯关键字 ⇒ 按关键字个数报 `takes at most 2 keyword arguments (N given)`；
    // ② 位置 `sequence` 与关键字 `sequence=` 同给 ⇒
    //    `argument for structseq() given by name ('sequence') and position (1)`；
    //    （`dict` 同名冲突**不可达**：位置 ≥ 2 再加关键字总数已 > 2 ⇒ ① 先报。）
    // ③ 两个来源都没有 ⇒ `structseq() missing required argument 'sequence' (pos 1)`
    //    ——**先于**未知关键字判定（实测 `foo=1` ⇒ missing，不是 unexpected）；
    // ④ 未知关键字 ⇒ `structseq() got an unexpected keyword argument '<名>'`
    //    ——**先于**序列形状校验（实测 `(1,), foo=1` ⇒ unexpected，不是长度错）；
    // ⑤ 校验次序：序列类型 → 第二实参必须是 dict → dict 字段（terminal_size 没有未命名字段
    //    ⇒ **非空** dict 一律 `got duplicate or unexpected field name(s)`）→ 序列长度。
    let positional_sequence = args.first().copied();
    let positional_dict = args.get(1).copied();
    let keyword_of = |name: &str| {
        kwargs
            .iter()
            .find(|(key, _)| instance.text_of(*key) == Some(name))
            .map(|(_, value)| *value)
    };
    let keyword_sequence = keyword_of("sequence");
    let keyword_dict = keyword_of("dict");
    let total = args.len() + kwargs.len();
    if !args.is_empty() && total > 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("structseq() takes at most 2 arguments ({total} given)"),
        ));
    }
    if args.is_empty() && kwargs.len() > 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "structseq() takes at most 2 keyword arguments ({} given)",
                kwargs.len()
            ),
        ));
    }
    if positional_sequence.is_some() && keyword_sequence.is_some() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "argument for structseq() given by name ('sequence') and position (1)",
        ));
    }
    let Some(sequence) = positional_sequence.or(keyword_sequence) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "structseq() missing required argument 'sequence' (pos 1)",
        ));
    };
    for (key, _) in kwargs {
        let Some(name) = instance.text_of(*key) else { continue };
        if name != "sequence" && name != "dict" {
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("structseq() got an unexpected keyword argument '{name}'"),
            ));
        }
    }
    let Some(items) = sequence_items(instance, sequence) else {
        return Err(instance.raise_builtin_error("TypeError", "constructor requires a sequence"));
    };
    if let Some(dictionary) = positional_dict.or(keyword_dict) {
        let Some(entries) = instance.dict_entries(dictionary) else {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "os.terminal_size() takes a dict as second arg, if any",
            ));
        };
        // `terminal_size` 的两个字段都由序列填满、且没有未命名字段 ⇒ 任何条目都是多余/重复
        // （照参照实测：`{'columns': 1}`／`{1: 2}` 都是同一条文案）。
        if !entries.is_empty() {
            return Err(instance.raise_builtin_error(
                "TypeError",
                "os.terminal_size() got duplicate or unexpected field name(s)",
            ));
        }
    }
    if items.len() != 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!(
                "os.terminal_size() takes a 2-sequence ({}-sequence given)",
                items.len()
            ),
        ));
    }
    let result_type = terminal_size_type(instance);
    let result = instance
        .alloc(AttributeObject::new(result_type, core::cell::RefCell::new(None)))
        .into_raw()
        .cast::<Header>();
    // 属性挂在**实例**上（类型只有一个、值逐次不同）；`set_attribute_value` 自己 `retain` ✓
    for (field, item) in [("columns", items[0]), ("lines", items[1])] {
        instance.set_attribute_value(result, field, item)?;
    }
    Ok(result)
}

/// **`posix.get_terminal_size(fd=1)`**（task-8）：终端宽度探测的**查询口**。
///
/// **如实登记的偏差** ✗：本层没有 `ioctl`（`CX-4`：stdlib 不碰平台接口）⇒ **恒抛 `OSError`**，
/// 口径照参照"目标不是终端"那一档（`[Errno 25] Inappropriate ioctl for device`）——
/// `Lib/shutil.py:1544-1548` 正是**捕获 `OSError` 后回退**到 `fallback` ✓ ⇒ 这条链照常成立 ✓。
/// 参数校验照参照 3.14.4 实测：关键字 ⇒ `posix.get_terminal_size() takes no keyword arguments`
/// （参照的 `fd` 是**位置参数** ✓）；多于 1 个位置实参 ⇒ `get_terminal_size expected at most 1
/// argument, got N`；非整数 ⇒ `'<类型>' object cannot be interpreted as an integer`。
pub(crate) fn get_terminal_size_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "posix.get_terminal_size() takes no keyword arguments",
        ));
    }
    if args.len() > 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("get_terminal_size expected at most 1 argument, got {}", args.len()),
        ));
    }
    if let Some(fd) = args.first() {
        if instance.int_value(*fd).is_none() {
            let name = instance.type_name(instance.type_of(*fd));
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("'{name}' object cannot be interpreted as an integer"),
            ));
        }
    }
    // 没有 ioctl：如实报"不是终端"（`shutil` 捕获 `OSError` 后回退 ✓）
    Err(instance.raise_builtin_error(
        "OSError",
        "[Errno 25] Inappropriate ioctl for device",
    ))
}

/// **`posix.isatty(fd)`**（round 92）：标准流 0／1／2 走宿主 `IsTerminal` ✓；能力表里的
/// fd（文件／管道／socket）一律 `False` ✓（参照里它们也几乎不会是 tty ✓）。
///
/// 动因：`Lib/_colorize.py` 的 `can_colorize()` 与 `test.support` 用 `os.isatty` ✓ —— 官方
/// `test__colorize` 直接 `mock.patch("os.isatty")` ✓，先前的 `os` 模块没有这个属性 ⇒
/// `AttributeError: <module …> does not have the attribute 'isatty'` ✗。
pub(crate) fn isatty_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(fd) = args
        .first()
        .copied()
        .and_then(|value| instance.int_value(value))
    else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "isatty() takes exactly one argument",
        ));
    };
    let answer = match fd {
        0 => std::io::stdin().is_terminal(),
        1 => std::io::stdout().is_terminal(),
        2 => std::io::stderr().is_terminal(),
        _ => false,
    };
    Ok(instance.new_bool(answer))
}

// ============================================================================
// `os.scandir`（round 93）：`shutil.rmtree`／`glob`／`tempfile` 一族都要它。
//
// 本层没有 `os.DirEntry`／`os.ScandirIterator` 的 C 载荷 ⇒ 用 **`AttributeObject` ＋
// 每实例类型字典里挂原生方法** 实现（与 `os.stat_result` 的每实例类型同一手法 ✓）：
// 数据字段放**实例字典**（`name`／`path` 等直接可读 ✓），方法挂**类型字典**
// （特殊方法 `__iter__`／`__next__`／`__enter__`／`__exit__` 必须按类型找 ✓）。
// 如实记 ✗：`is_dir()`／`is_file()` 不收 `follow_symlinks` 语义（本层 `fs` 的 `stat` 跟随叶子 ✓），
// 只接受该关键字以免 `TypeError` ✓。
// ============================================================================

/// 给 `AttributeObject` 写一个**借用语义**的属性（值的新引用用完即还 ✓）。
pub(crate) fn set_data_attribute(instance: &Instance, object: NonNull<Header>, name: &str, value: NonNull<Header>) {
    let _ = instance.set_attribute_value(object, name, value);
    instance.release(value);
}

/// 读一个属性（**新引用**；没有就 `None` ✓）。
pub(crate) fn get_data_attribute(instance: &Instance, object: NonNull<Header>, name: &str) -> Option<NonNull<Header>> {
    instance.attribute_optional_of(object, name).ok().flatten()
}

/// 取"绑定 self"：绑定调用给 `bound` ✓，**非绑定**调用（`type(e).__fspath__(e)` ——
/// `Lib/os.py` 的 `fspath` 正是这么调的 ✓）把**第一个位置实参**当 self ✓。
pub(crate) fn native_self(bound: Option<NonNull<Header>>, args: &[NonNull<Header>]) -> Option<NonNull<Header>> {
    bound.or_else(|| args.first().copied())
}

/// 每实例的 `os.DirEntry`／`os.ScandirIterator` 类型（缺失就建，并把方法挂进**类型字典** ✓）。
pub(crate) fn scandir_type(instance: &Instance, type_name: &'static str) -> NonNull<pyawa_core::TypeObject> {
    if let Some(existing) = instance.type_named(type_name) {
        return existing;
    }
    let ty = instance.new_attribute_type(type_name);
    let methods: &[(&str, pyawa_core::NativeFn)] = if type_name == "os.DirEntry" {
        &[
            ("is_dir", dir_entry_is_dir as pyawa_core::NativeFn),
            ("is_file", dir_entry_is_file as pyawa_core::NativeFn),
            ("stat", dir_entry_stat as pyawa_core::NativeFn),
            ("inode", dir_entry_inode as pyawa_core::NativeFn),
            ("__fspath__", dir_entry_fspath as pyawa_core::NativeFn),
            // **`DirEntry.is_junction()`**（round 93）：POSIX 没有 Windows junction ⇒ 恒 `False` ✓
            // （`Lib/shutil.py` 的 `rmtree` 直接调它 ✗ ⇒ 先前 `AttributeError` 让 `shutil.rmtree` 断 ✓）。
            ("is_junction", dir_entry_is_junction as pyawa_core::NativeFn),
            // **`DirEntry.is_symlink()`**（round 93）：`os.walk` 靠它决定"不跟进链接目录" ✓
            // （`shutil.rmtree` 经 `os.walk` 走到它 ✗ ⇒ 先前 `AttributeError` 让 rmtree 一个子项都不删 ✗）。
            ("is_symlink", dir_entry_is_symlink as pyawa_core::NativeFn),
        ]
    } else {
        &[
            ("__iter__", scandir_iter_native as pyawa_core::NativeFn),
            ("__next__", scandir_next_native as pyawa_core::NativeFn),
            ("__enter__", scandir_iter_native as pyawa_core::NativeFn),
            ("__exit__", scandir_exit_native as pyawa_core::NativeFn),
            ("close", scandir_close_native as pyawa_core::NativeFn),
        ]
    };
    for (name, handler) in methods {
        let function = crate::builtins_module::make_native(instance, name, *handler);
        instance.set_type_attribute(ty, name, function);
    }
    ty
}

/// 造一个 `os.DirEntry`（字段：`name`／`path`／`_is_dir`／`_is_file`／`_stat`／`_inode` ✓）。
pub(crate) fn make_dir_entry(
    instance: &Instance,
    name: NonNull<Header>,
    path: NonNull<Header>,
    is_dir: bool,
    is_file: bool,
    is_symlink: bool,
    stat: NonNull<Header>,
    inode: i64,
) -> NonNull<Header> {
    let ty = scandir_type(instance, "os.DirEntry");
    let object = instance
        .alloc(AttributeObject::new(ty, core::cell::RefCell::new(None)))
        .into_raw()
        .cast::<Header>();
    set_data_attribute(instance, object, "name", name);
    set_data_attribute(instance, object, "path", path);
    let dir_value = instance.new_bool(is_dir);
    set_data_attribute(instance, object, "_is_dir", dir_value);
    let file_value = instance.new_bool(is_file);
    set_data_attribute(instance, object, "_is_file", file_value);
    let link_value = instance.new_bool(is_symlink);
    set_data_attribute(instance, object, "_is_symlink", link_value);
    set_data_attribute(instance, object, "_stat", stat);
    let inode_value = instance.new_int(inode);
    set_data_attribute(instance, object, "_inode", inode_value);
    // **不要再还**（round 93 真 bug 修 ✗）：`set_data_attribute` 自己已经把传入的新引用还了 ✓
    // —— 先前这里又 `release(name)`／`release(path)`／`release(stat)` ⇒ **双放** ⇒
    // `entry.name` 读到被复用的内存（实测拿到 `<built-in function __next__>` 一类垃圾 ✗）。
    object
}

/// 解析 `DirEntry.is_dir(follow_symlinks=…)` 的"跟不跟链接"（两个实参位置形式都收 ✓）。
pub(crate) fn entry_follow_symlinks(args: &[NonNull<Header>], kwargs: &[(NonNull<Header>, NonNull<Header>)], instance: &Instance) -> bool {
    for (key, value) in kwargs {
        if instance.text_of(*key) == Some("follow_symlinks") {
            return instance.truth_of(*value);
        }
    }
    match args.first() {
        Some(value) => instance.truth_of(*value),
        None => true,
    }
}

/// `DirEntry.is_dir(follow_symlinks=True)`（参数只为兼容：本层 `fs_stat` 跟随叶子 ✓）。
pub(crate) fn dir_entry_is_dir(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(this) = native_self(bound, _args) else {
        return Err(instance.raise_builtin_error("TypeError", "is_dir() 缺少 self"));
    };
    // **`follow_symlinks=False`**（round 93）：符号链接本身**不是**目录 ✓ —— `os.walk` 的
    // `os._walk_symlinks_as_files` 模式直接 `entry.is_dir(follow_symlinks=False)` ✓；先前一律
    // 按 `fs_stat`（跟随叶子）给 True ⇒ `shutil.rmtree` 把链接当目录递归 ⇒ `NotADirectoryError` ✗。
    let follow = entry_follow_symlinks(_args, _kwargs, instance);
    let Some(value) = get_data_attribute(instance, this, "_is_dir") else {
        return Err(instance.raise_builtin_error("AttributeError", "_is_dir"));
    };
    let mut answer = instance.truth_of(value);
    instance.release(value);
    if answer && !follow {
        if let Some(link) = get_data_attribute(instance, this, "_is_symlink") {
            answer = !instance.truth_of(link);
            instance.release(link);
        }
    }
    Ok(instance.new_bool(answer))
}

/// `DirEntry.is_file(follow_symlinks=True)`。
pub(crate) fn dir_entry_is_file(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(this) = native_self(bound, _args) else {
        return Err(instance.raise_builtin_error("TypeError", "is_file() 缺少 self"));
    };
    let follow = entry_follow_symlinks(_args, _kwargs, instance);
    let Some(value) = get_data_attribute(instance, this, "_is_file") else {
        return Err(instance.raise_builtin_error("AttributeError", "_is_file"));
    };
    let mut answer = instance.truth_of(value);
    instance.release(value);
    if answer && !follow {
        if let Some(link) = get_data_attribute(instance, this, "_is_symlink") {
            answer = !instance.truth_of(link);
            instance.release(link);
        }
    }
    Ok(instance.new_bool(answer))
}

/// `DirEntry.stat(follow_symlinks=True)`：返回创建时抓到的 `os.stat_result` ✓。
pub(crate) fn dir_entry_stat(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(this) = native_self(bound, _args) else {
        return Err(instance.raise_builtin_error("TypeError", "stat() 缺少 self"));
    };
    get_data_attribute(instance, this, "_stat")
        .ok_or_else(|| instance.raise_builtin_error("AttributeError", "_stat"))
}

/// `DirEntry.is_symlink()`（round 93）：创建条目时由 `fs` 的 `readlink` 槽探出 ✓。
pub(crate) fn dir_entry_is_symlink(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(this) = native_self(bound, _args) else {
        return Err(instance.raise_builtin_error("TypeError", "is_symlink() 缺少 self"));
    };
    let Some(value) = get_data_attribute(instance, this, "_is_symlink") else {
        return Err(instance.raise_builtin_error("AttributeError", "_is_symlink"));
    };
    let answer = instance.truth_of(value);
    instance.release(value);
    Ok(instance.new_bool(answer))
}

/// `DirEntry.is_junction()`：POSIX 无 junction 语义 ⇒ 恒 `False` ✓。
pub(crate) fn dir_entry_is_junction(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    Ok(instance.new_bool(false))
}

/// `DirEntry.inode()`。
pub(crate) fn dir_entry_inode(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(this) = native_self(bound, _args) else {
        return Err(instance.raise_builtin_error("TypeError", "inode() 缺少 self"));
    };
    get_data_attribute(instance, this, "_inode")
        .ok_or_else(|| instance.raise_builtin_error("AttributeError", "_inode"))
}

/// `DirEntry.__fspath__()`：返回 `path` ✓（`os.fspath(entry)` 与 `open(entry)` 靠它 ✓）。
pub(crate) fn dir_entry_fspath(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(this) = native_self(bound, _args) else {
        return Err(instance.raise_builtin_error("TypeError", "__fspath__() 缺少 self"));
    };
    get_data_attribute(instance, this, "path")
        .ok_or_else(|| instance.raise_builtin_error("AttributeError", "path"))
}

/// `ScandirIterator.__iter__()`（也作 `__enter__`）：返回自身 ✓。
pub(crate) fn scandir_iter_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(this) = native_self(bound, _args) else {
        return Err(instance.raise_builtin_error("TypeError", "__iter__() 缺少 self"));
    };
    Ok(instance.retain(this))
}

/// `ScandirIterator.__next__()`：按 `_index` 取 `_entries` 的下一个 ✓；取完报 `StopIteration` ✓。
pub(crate) fn scandir_next_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(this) = native_self(bound, _args) else {
        return Err(instance.raise_builtin_error("TypeError", "__next__() 缺少 self"));
    };
    let Some(entries) = get_data_attribute(instance, this, "_entries") else {
        return Err(instance.raise_builtin_error("StopIteration", ""));
    };
    let index = get_data_attribute(instance, this, "_index")
        .and_then(|value| instance.int_of(value))
        .and_then(|value| value.to_i64())
        .unwrap_or(0)
        .max(0) as usize;
    let items = instance.list_items(entries).unwrap_or_default();
    if index >= items.len() {
        instance.release(entries);
        return Err(instance.raise_builtin_error("StopIteration", ""));
    }
    let item = items[index];
    instance.retain(item);
    instance.release(entries);
    let next_index = instance.new_int((index + 1) as i64);
    set_data_attribute(instance, this, "_index", next_index);
    Ok(item)
}

/// `ScandirIterator.__exit__()`：与参照一致地"关闭"（本层没有系统句柄 ⇒ 只清 `_entries` ✓）。
pub(crate) fn scandir_exit_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(this) = native_self(bound, _args) else {
        return Err(instance.raise_builtin_error("TypeError", "__exit__() 缺少 self"));
    };
    let empty = instance.new_list(Vec::new());
    set_data_attribute(instance, this, "_entries", empty);
    Ok(instance.new_none())
}

/// `ScandirIterator.close()`。
pub(crate) fn scandir_close_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    _args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    scandir_exit_native(instance, bound, _args, _kwargs)
}

/// **`posix.scandir(path='.')`**（round 93）：返回 `os.ScandirIterator` ✓（条目字段与 `DirEntry` 方法
/// 见上；`name`／`path` 的 `str`／`bytes` 形态跟输入走 ✓）。
pub(crate) fn scandir_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    for (key, _value) in kwargs {
        if let Some(name) = instance.text_of(*key) {
            return Err(instance.raise_builtin_error(
                "TypeError",
                &format!("scandir() got an unexpected keyword argument '{name}'"),
            ));
        }
    }
    if args.len() > 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("scandir() takes at most 1 argument ({} given)", args.len()),
        ));
    }
    let path = match args.first().copied() {
        Some(value) if instance.type_of(value) != instance.singletons().none_type() => {
            path_argument(instance, value, "scandir")?
        }
        _ => PathArgument { bytes: b".".to_vec(), display: "'.'".to_owned(), want_bytes: false },
    };
    let names = match instance.fs_listdir(&path.bytes) {
        Ok(names) => names,
        Err(error) => return Err(fs_error_with_display(instance, error, &path.display)),
    };
    let mut entries: Vec<NonNull<Header>> = Vec::with_capacity(names.len());
    for raw_name in names {
        let mut joined = path.bytes.clone();
        if !joined.ends_with(b"/") {
            joined.push(b'/');
        }
        joined.extend_from_slice(&raw_name);
        let info = instance.fs_stat(&joined).ok();
        let (is_dir, is_file) = match info {
            Some(info) => (info.is_dir, !info.is_dir),
            None => (false, false),
        };
        let inode = info.map(|info| info.ino as i64).unwrap_or(0);
        // `readlink` 成功 ⇒ 是符号链接 ✓（`fs_stat` 跟随叶子，探不出"链接本身" ✓）。
        let is_symlink = instance.fs_readlink(&joined).is_ok();
        let times = instance.fs_stat_times(&joined).ok();
        let stat = match info {
            Some(info) => build_stat_result(instance, info, times)?,
            None => build_stat_result(
                instance,
                pyawa_capabilities::fs::FileInfo {
                    size: 0,
                    mode: 0,
                    is_dir: false,
                    dev: 0,
                    ino: 0,
                },
                None,
            )?,
        };
        let name = if path.want_bytes {
            instance.new_bytes(&raw_name)
        } else {
            decode_path_text(instance, &raw_name)?
        };
        let path_text = if path.want_bytes {
            instance.new_bytes(&joined)
        } else {
            decode_path_text(instance, &joined)?
        };
        entries.push(make_dir_entry(
            instance, name, path_text, is_dir, is_file, is_symlink, stat, inode,
        ));
    }
    let iterator_type = scandir_type(instance, "os.ScandirIterator");
    let iterator = instance
        .alloc(AttributeObject::new(iterator_type, core::cell::RefCell::new(None)))
        .into_raw()
        .cast::<Header>();
    let entries_list = instance.new_list(entries);
    set_data_attribute(instance, iterator, "_entries", entries_list);
    let zero = instance.new_int(0);
    set_data_attribute(instance, iterator, "_index", zero);
    Ok(iterator)
}

/// **`posix.utime(path, times=None, *, ns=None, ...)`**（round 107）：走 `fs` 的 `utime` 槽 ✓。
///
/// 口径：`times` 收二元组（int／float 秒 ✓）或 `None`（＝当前时间 ✓）；`ns` 关键字收二元组
/// （纳秒 → 秒，截断 ✓ —— ABI 只有秒级槽，如实记 ✗）。官方 `test_unicode_file` 的
/// `os.utime(path, (0,0))`／`os.utime(path, None)` ✓。
pub(crate) fn utime_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(path_value) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "utime() missing required argument 'path'",
        ));
    };
    let path = path_argument(instance, path_value, "utime")?;
    // **`follow_symlinks=False`**（round 109）：走能力层的 `lutime` 追加槽（不跟随最后一段 ✓）——
    // `shutil.copy2(src_link, dst, follow_symlinks=False)` 要给链接自身回填 ns 时间 ✓；
    // 跟随语义对**断链**会 `ENOENT` ✗（`test_copytree_dangling_symlinks` ✓）。
    let follow_symlinks = kwargs
        .iter()
        .find_map(|(key, value)| (instance.text_of(*key) == Some("follow_symlinks")).then_some(*value))
        .map(|value| instance.truth_of(value))
        .unwrap_or(true);
    // `ns=` 优先（参照里 ns／times 互斥 ✓，同时给 ⇒ ValueError）
    let ns_keyword = kwargs
        .iter()
        .find_map(|(key, value)| (instance.text_of(*key) == Some("ns")).then_some(*value));
    let times_keyword = kwargs
        .iter()
        .find_map(|(key, value)| (instance.text_of(*key) == Some("times")).then_some(*value));
    let times_arg = args.get(1).copied().or(times_keyword);
    if ns_keyword.is_some() && times_arg.is_some() {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "utime: you may specify either 'times' or 'ns' but not both",
        ));
    }
    if !follow_symlinks {
        let (atime_ns, mtime_ns) = if let Some(ns) = ns_keyword {
            pair_nanoseconds(instance, ns, true)?
        } else if let Some(times) = times_arg {
            if instance.type_of(times) == instance.singletons().none_type() {
                (0i64, 0i64)
            } else {
                pair_nanoseconds(instance, times, false)?
            }
        } else {
            (0i64, 0i64)
        };
        return match instance.fs_lutime(&path.bytes, atime_ns, mtime_ns) {
            Ok(()) => Ok(instance.retain(instance.singletons().none())),
            Err(error) => Err(fs_error_with_display(instance, error, &path.display)),
        };
    }
    // **纳秒级 `utime`**（round 109）：旧的秒级槽会丢小数 ⇒ `shutil.copystat` 的 `st_mtime` 比较当场红 ✗
    //（官方 `test_filecmp` 的浅比较辅助 ✓）；新追加槽 `utime_ns` 直接送 ns ✓。
    let (atime_ns, mtime_ns) = if let Some(ns) = ns_keyword {
        pair_nanoseconds(instance, ns, true)?
    } else if let Some(times) = times_arg {
        if instance.type_of(times) == instance.singletons().none_type() {
            (0i64, 0i64)
        } else {
            pair_nanoseconds(instance, times, false)?
        }
    } else {
        (0i64, 0i64)
    };
    match instance.fs_utime_ns(&path.bytes, atime_ns, mtime_ns) {
        Ok(()) => Ok(instance.retain(instance.singletons().none())),
        Err(error) => Err(fs_error_with_display(instance, error, &path.display)),
    }
}

/// 从二元组取 `(atime, mtime)` 秒值（`ns=true` ⇒ 纳秒 → 秒，截断 ✓）。

/// **纳秒形态**（round 109，`lutime` 追加槽用 ✓）：`ns=True` 的元组本身就是 ns ✓；
/// `times` 元组（int/float 秒）乘以 1e9 ✓。
pub(crate) fn pair_nanoseconds(
    instance: &Instance,
    value: NonNull<Header>,
    ns: bool,
) -> Result<(i64, i64), pyawa_core::ExecError> {
    let Some(items) = instance.tuple_items(value) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "utime: 'times' must be either a tuple of two ints or None",
        ));
    };
    if items.len() != 2 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "utime: 'times' must be either a tuple of two ints or None",
        ));
    }
    let convert = |item: NonNull<Header>| -> Result<i64, pyawa_core::ExecError> {
        if let Some(number) = instance.int_of(item).and_then(|number| number.to_i64()) {
            return Ok(if ns { number } else { number.saturating_mul(1_000_000_000) });
        }
        if !ns {
            if let Some(number) = instance.float_value(item) {
                return Ok((number * 1_000_000_000.0) as i64);
            }
        }
        Err(instance.raise_builtin_error(
            "TypeError",
            "utime: 'times' must be either a tuple of two ints or None",
        ))
    };
    Ok((convert(items[0])?, convert(items[1])?))
}
/// **`posix.chmod(path, mode)`**（round 97）：走 `fs` 的 `chmod` 槽 ✓。
///
/// 动因：官方 `test_tempfile` 的收尾用例 `os.chmod(...)` ✗（`'module' object has no attribute 'chmod'`）；
/// `shutil.copystat`／`test_shutil` 一族同样要 ✓。
pub(crate) fn chmod_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (Some(path_value), Some(mode_value)) = (args.first().copied(), args.get(1).copied()) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "chmod() takes exactly 2 arguments",
        ));
    };
    let path = path_argument(instance, path_value, "chmod")?;
    let Some(mode) = instance.int_of(mode_value).and_then(|value| value.to_i64()) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "an integer is required",
        ));
    };
    match instance.fs_chmod(&path.bytes, mode as u32) {
        Ok(()) => Ok(instance.retain(instance.singletons().none())),
        Err(error) => Err(fs_error_with_display(instance, error, &path.display)),
    }
}

/// **`posix.putenv(key, value)`**（round 92）：真改进程环境（`os.environ` 的写路径 ✓）。
///
/// 动因：`Lib/os.py` 的 `_Environ.__setitem__` 直接调**模块级** `putenv` / `unsetenv`
/// （它们来自 `from posix import *` ✓）—— 先前 posix 没有这两个名字 ⇒
/// `NameError: name 'putenv' is not defined` ✗（官方 `test__colorize` / `test_mimetypes` 的
/// 环境变量夹具当场踩到 ✓；`test.support` 大量用 `os.environ` 做夹具 ✓）。
/// `std::env` 不在 `T-CX-4` 的禁面里（同 `getcwd` 的 `std::env::current_dir` 先例 ✓）。
pub(crate) fn putenv_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let (Some(key), Some(value)) = (args.first().copied(), args.get(1).copied()) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "putenv() takes exactly 2 arguments",
        ));
    };
    let (Some(key), Some(value)) = (env_text(instance, key), env_text(instance, value)) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "str expected, not bytes-like",
        ));
    };
    if key.contains('=') || key.is_empty() {
        return Err(instance.raise_builtin_error(
            "ValueError",
            "illegal environment variable name",
        ));
    }
    pyawa_core::host_env::set_var(&key, &value);
    Ok(instance.retain(instance.singletons().none()))
}

/// **`posix.unsetenv(key)`**（round 92）：从进程环境删一个名字（不存在 ⇒ 静默成功 ✓）。
pub(crate) fn unsetenv_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    _kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, pyawa_core::ExecError> {
    let Some(key) = args.first().copied() else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "unsetenv() takes exactly 1 argument",
        ));
    };
    let Some(key) = env_text(instance, key) else {
        return Err(instance.raise_builtin_error(
            "TypeError",
            "str expected, not bytes-like",
        ));
    };
    pyawa_core::host_env::remove_var(&key);
    Ok(instance.retain(instance.singletons().none()))
}

/// 取环境变量名／值的文本（`str` 或 `bytes`；取不到给 `None`）。
pub(crate) fn env_text(instance: &Instance, value: NonNull<Header>) -> Option<String> {
    if let Some(text) = instance.text_of(value) {
        return Some(text.to_owned());
    }
    instance
        .bytes_value(value)
        .and_then(|bytes| String::from_utf8(bytes.to_vec()).ok())
}

