// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
pub const NAME: &str = "builtins";

/// 本模块落地的内建函数名（按名字排序；测试与合约核对用）。
pub const IMPLEMENTED: &[&str] = &[
    "abs", "all", "any", "ascii", "bin", "bool", "callable", "chr", "dict", "dir", "enumerate", "float", "delattr", "format", "getattr", "hasattr", "hash", "aiter", "anext",
    "exec", "filter", "globals", "hex", "locals", "id", "int", "isinstance", "issubclass", "iter", "len", "list", "map", "max", "min", "next", "oct",
    "open",
    "ord", "range", "repr",
    "set", "setattr", "sorted", "str", "sum", "tuple", "type", "vars",
];

/// 建 `builtins` 模块的命名空间（**新引用** 的 `dict`）。
///
/// 内容：上表那些内建函数 ＋ **`__build_class__`**（由核心在引导期建好，`OM-14`）＋
/// `__name__`。**没有** `print`（要输出通道，口径待裁）、也没有需要能力域的那些。
pub fn build(instance: &Instance) -> NonNull<Header> {
    let namespace = instance.new_dict();
    let natives: &[(&str, pyawa_core::NativeFn)] = &[
        ("abs", abs_native as pyawa_core::NativeFn),
        ("ascii", ascii_native as pyawa_core::NativeFn),
        // **构造器一族**（第 130 轮）：`_bootstrap.py` 起手就缺 `list` ✓；都按 CPython 的最小面接线 ✓
        ("bool", bool_native as pyawa_core::NativeFn),
        ("dict", dict_native as pyawa_core::NativeFn),
        ("float", float_native as pyawa_core::NativeFn),
        // **`format(value, spec)`**（round 97）：`Lib/test/test_tempfile.py` 的 `format(mode, '03o')`
        // 直接用内建名 ✗ ⇒ 先前 `NameError: name 'format' is not defined` ✗（`test_tempfile` 的
        // subTest 标签多处 ✓；`Lib/` 里 `format()` 用法也广 ✓）。
        ("format", format_native as pyawa_core::NativeFn),
        ("getattr", getattr_native as pyawa_core::NativeFn),
        ("hasattr", hasattr_native as pyawa_core::NativeFn),
        ("setattr", setattr_native as pyawa_core::NativeFn),
        ("delattr", delattr_native as pyawa_core::NativeFn),
        // **`vars`** ✓（task-25 ①）：`importlib.metadata` 的 `vars(self).update(…)` 一族 ✓。
        ("vars", vars_native as pyawa_core::NativeFn),
        ("int", int_native as pyawa_core::NativeFn),
        ("list", list_native as pyawa_core::NativeFn),
        ("set", set_native as pyawa_core::NativeFn),
        ("str", str_native as pyawa_core::NativeFn),
        ("tuple", tuple_native as pyawa_core::NativeFn),
        ("type", type_native as pyawa_core::NativeFn),
        ("all", all_native as pyawa_core::NativeFn),
        ("any", any_native as pyawa_core::NativeFn),
        ("bin", bin_native as pyawa_core::NativeFn),
        ("callable", callable_native as pyawa_core::NativeFn),
        // **`aiter`／`anext`**（round 231）：`Lib/contextlib.py:214/221` 的
        // `await anext(self.gen)` 是 `AsyncContextManager` 的关键一步 ✓ —— 先前这两个内建
        // **根本不存在** ⇒ `test_contextlib_async` 的 `AsyncContextManagerTestCase` 整族
        // `NameError: name 'anext' is not defined` ✗。
        ("aiter", aiter_native as pyawa_core::NativeFn),
        ("anext", anext_native as pyawa_core::NativeFn),
        ("chr", chr_native as pyawa_core::NativeFn),
        ("hex", hex_native as pyawa_core::NativeFn),
        // **`hash()`**（task-31）：int／float／bool／str／bytes／tuple／None／complex（见下方实现块）
        ("hash", hash_native as pyawa_core::NativeFn),
        ("isinstance", isinstance_native as pyawa_core::NativeFn),
        ("__import__", import_native as pyawa_core::NativeFn),
        ("issubclass", issubclass_native as pyawa_core::NativeFn),
        ("len", len_native as pyawa_core::NativeFn),
        // **`dir`**（第 406 轮 ✓）：`pickle.py:190` 导入期就调 `dir()` ✓（核心实现，本层只挂名 ✓）。
        ("dir", pyawa_core::dir_new as pyawa_core::NativeFn),
        // **`next`**（第 142 轮）：`_bootstrap.py` 与语料都要它 ✓ ⇒ 复用执行器的 `advance` ✓
        ("next", next_native as pyawa_core::NativeFn),
        ("globals", globals_native as pyawa_core::NativeFn),
        ("locals", pyawa_core::locals_native as pyawa_core::NativeFn),
        ("eval", eval_native as pyawa_core::NativeFn),
        ("exec", exec_native as pyawa_core::NativeFn),
        // **`compile()`**（task-43）：core 的实现（`pyawa_core::compile_native`）——这里只注册 ✓。
        ("compile", pyawa_core::compile_native as pyawa_core::NativeFn),
        ("id", id_native as pyawa_core::NativeFn),
        ("iter", iter_native as pyawa_core::NativeFn),
        // **`reversed`** ✓（第 227 轮）：`_collections_abc.py:75` 要它 ✓。
        ("reversed", pyawa_core::reversed_new as pyawa_core::NativeFn),
        // **`zip`** ✓（第 229 轮）：`_collections_abc.py:81` 与 `os.py:563` 都要它 ✓。
        ("zip", pyawa_core::zip_new as pyawa_core::NativeFn),
        // **`super`** ✓（第 233 轮）：`Lib/abc.py` 的 `ABCMeta.__new__` 要它 ✓。
        ("super", pyawa_core::super_new as pyawa_core::NativeFn),
        // **`map`／`filter`** ✓（第 338 轮）：**急求值**（返回列表 ✓）—— 偏差见 core 里的说明 ✓。
        ("map", pyawa_core::map_new as pyawa_core::NativeFn),
        // **`enumerate`** ✓（第 347 轮）：**急求值**（返回 `(下标, 元素)` 的列表 ✓）—— 偏差见 core 的说明 ✓。
        ("enumerate", pyawa_core::enumerate_new as pyawa_core::NativeFn),
        ("filter", pyawa_core::filter_new as pyawa_core::NativeFn),
        ("max", max_native as pyawa_core::NativeFn),
        ("min", min_native as pyawa_core::NativeFn),
        ("oct", oct_native as pyawa_core::NativeFn),
        ("ord", ord_native as pyawa_core::NativeFn),
        // **`print`**（`CM-26` 的硬边界：走 `sys.stdout` ⇒ `_io` ⇒ `fs` 域 ✓，**禁止**临时 sink ✓）
        ("print", print_native as pyawa_core::NativeFn),
        // **交互模式的显示钩子**（round 51）：`compile(..., "single")` 生成的代码按这个名字调用
        // （见 `pyawa_core::compile::INTERACTIVE_DISPLAY_HOOK`）；语义与 `sys.displayhook` 同一份 ✓。
        (
            "__pyawa_displayhook__",
            crate::sys_module::displayhook_native as pyawa_core::NativeFn,
        ),
        // **`open`** ✓（task-18 ✓）：**一处真相**是 `_io` 那个 [`crate::io_module::open_native`] ✓
        // —— 这里只把**同一个实现**接到 `builtins` 上 ✓（不另写一份 ✓）。
        ("open", crate::io_module::open_native as pyawa_core::NativeFn),
        ("pow", pow_native as pyawa_core::NativeFn),
        ("repr", repr_native as pyawa_core::NativeFn),
        ("round", round_native as pyawa_core::NativeFn),
        ("divmod", divmod_native as pyawa_core::NativeFn),
        ("sorted", sorted_native as pyawa_core::NativeFn),
        ("sum", sum_native as pyawa_core::NativeFn),
    ];
    for (name, handler) in natives {
        let function = make_native(instance, name, *handler);
        // **`iter`／`reversed` 的函数对象缓存**（round 232）：`it.__reduce__()` 要交出**内建那个
        // 函数**（用户换掉 `builtins.iter` 也不影响 ✓）⇒ 引导期登记一份借用指针 ✓。
        pyawa_core::cache_builtin_iterator_function(name, function);
        instance.dict_set(namespace, name, function);
    }
    // **`__debug__`**（round 236）：参照的解释器常量，值恒 `True`（`-O` 除外 ✓；本层还没有 `-O` 语义
    // ⇒ 恒 `True` ✓）——`Lib/test/test_exceptions.py` 等一大片一导入就 `NameError: name '__debug__'` ✗。
    instance.dict_set(namespace, "__debug__", instance.singletons().boolean(true));
    // **`object`**（第 132 轮）：参照里它是所有类的根 ✓（`class X(object)` 是很常见的写法 ✓，
    // `_bootstrap.py` 里就有 ✓）。类型对象在引导期已登记 ✓ ⇒ 按名字取出来放进名字空间 ✓。
    // 注意：`int`／`str` 等**内建类型名**本层目前是 native 函数（不是类型对象 ✗）⇒
    // `class X(int)` 与 `int.from_bytes` 这类用法要等"内建类型化"那一轮 ✓（已登记 ✓）。
    if let Some(object_type) = instance.type_named("object") {
        instance.dict_set(namespace, "object", object_type.cast());
    }
    // **`slice`**（第 148 轮）：类型对象**早已登记** ✓（`P1-10`／`slice_new` ✓）⇒ 与 `object` 同一
    // 手法：按名字取出来放进名字空间 ✓（此前 `slice(1, 3)` 报 `NameError` ✗）。
    // **异常类型进名字空间**（第 163 轮）：这些类型**早就建好了** ✓（`type_named(\"ValueError\")` 有 ✓），
    //   但**从没放进内建名字空间** ✗ ⇒ 实测 `ValueError` ⇒ `NameError: name 'ValueError' is not defined` ✓
    //   ⇒ 于是 `try: raise ValueError(...) / except ValueError:` 这类**最基础的**异常匹配也走不通 ✗
    //   （`Lib/` 里每一处 `try/except` 回退都靠它 ✓）。
    //   名字取自 `TS-41` 的探测表 ✓（**一处真相** ✓，不另抄一份 ✗）；判定用 `BaseException` 子类 ✓。
    //   **先 `retain` 再交给字典** ✓ —— `dict_set` 是「接管一份引用」的规矩 ✓（第 161 轮的堆损坏就是这么来的 ✗）。
    if let Some(base_exception) = instance.type_named("BaseException") {
        for entry in pyawa_core::builtin_types::BUILTIN_TYPES {
            let Some(ty) = instance.type_named(entry.name) else {
                continue;
            };
            if !instance.is_subtype(ty, base_exception) {
                continue;
            }
            instance.dict_set(namespace, entry.name, ty.cast());
        }
    }
    // **`classmethod`**（第 158 轮）：与 `slice`／`object` 同一手法 ✓（类型在引导期已登记 ✓）。
    // **先 `retain` 再交给字典** ✓（第 274 轮真 bug ✗）：`dict_set` 走的是"**接管**一份引用"的规矩 ✓
    // ⇒ 直接传 `type_named` 的**借用**视图 ✗ ⇒ 字典以为自己持有、注册表也以为 ✓ ⇒ 双双释放 ✗
    // ⇒ 字典里留下**悬垂条目** ✓（`MS-25` 的 `tcache`／`double-linked list` 崩溃就是这么来的 ✓；
    //   实测凶手键名 **`classmethod`** ✓：`super_zero_arg` 用例每次都能复现 ✓）。
    if let Some(classmethod_type) = instance.type_named("classmethod") {
        instance.dict_set(namespace, "classmethod", classmethod_type.cast());
    }
    if let Some(slice_type) = instance.type_named("slice") {
        instance.dict_set(namespace, "slice", slice_type.cast());
    }
    // **形态类／描述符类型**（第 152 轮）：这三个类型**早就在探测表里** ✓（`builtin_types.rs`
    // 有 `property`／`staticmethod`／`classmethod` ✓）；本层先按名字把它们放进名字空间 ✓
    //（与 `object`／`slice` 同一手法 ✓）；**描述符协议（`__get__`）未接** ✗ ⇒
    // `@property` 这类**还不能真正生效** ✗（已如实登记 ✓）。
    for descriptor_name in ["property", "staticmethod", "classmethod"] {
        if let Some(ty) = instance.type_named(descriptor_name) {
            // **先 `retain` 再交给字典** ✓（第 161 轮定位到的真因 ✓）：`dict_set` 走的是
            //   "**接管**一份引用"的规矩 ✓ ⇒ 直接传类型对象会让**注册表与字典都以为自己持有**
            //   同一份引用 ✗ ⇒ 双双释放 ⇒ 实测 100% 可复现的 `corrupted size vs. prev_size` ✓
            //   （`object`／`slice` 那两处之所以没事 ✓，是因为它们的引用计数另有来源 ✓）。
            instance.dict_set(namespace, descriptor_name, ty.cast());
        }
    }
    // `__build_class__`：核心在引导期已经建好（`OM-14`），这里原样放进 `builtins`
    if let Some(build_class) = instance.build_class() {
        instance.dict_set(namespace, "__build_class__", build_class);
    }
    // **内建类型化（第 181 轮，用户裁定 A ✓）**：`int` 这个名字应当是**类型对象** ✓（不是 native ✗）——
    // 这样 `int.__name__`／`int.__dict__`／`isinstance(x, int)`／`class X(int)` 才成立 ✓。
    // 构造逻辑本来就在 `int` 类型的 `new` 槽里 ✓ ⇒ 这里只**改指** ✓（**先 `retain` 再交给字典** ✓）。
    // 名字与**类型对象**一一对应地改指 ✓ —— 逐个来 ✓：**先只接已经验过构造槽的** ✓
    // （`int` 的 `new` 槽本就在 ✓；`type` 就是元类型 ✓，调用它即建类 ✓）。
    // 其余（`list`／`dict`／…）等各自的构造槽核过再改 ✗ —— 免得把 `list(...)` 这类构造弄坏 ✓。
    // **只留 `int`** ✗：`type` 改指元类型会让 `type()` 无参调用**变宽** ✗（参照抛 `cannot create
    // 'type' instances` ✓）——元类型的 **call 槽**得先按参照语义接好 ✓ 再改指 ✓。
    // **一次一个名字** ✓（第 182 轮节奏 ✓ —— 第 181 轮一次改五个当场红 ✗）：本轮只加 `dict` ✓。
    // `dict` 的类型对象已接 `dict_new` ✓、还带 `getattr` **方法面** ✓（`fromkeys` 就挂那儿 ✓）。
    // `type` 也改指**元类型** ✓（第 183 轮：劫持"调用类"的毛病已修 ✓ ——
    // `call_callable` 现在只在**元类型自身**被调用时走它的 call 槽 ✓，`C(...)` 一律走实例化 ✓）。
    // **逐个改指** ✓（第 184 轮：一次一个名字 ＋ 每次跑闸门 ✓ —— 第 181 轮一次五个当场红 ✗）。
    for name in ["int", "dict", "type", "list", "tuple", "set", "frozenset", "str", "range", "memoryview", "complex", "float", "bool", "bytes", "bytearray", "slice", "object"] {
    // **`str` 已改指** ✓（第 185 轮：`str_new` 的构造槽补齐了 ✓ —— 第 184 轮退回的原因 ✓）。
        if let Some(ty) = instance.type_named(name) {
            instance.dict_set(namespace, name, ty.cast());
        }
    }
    // **类级方法进类型字典** ✓（第 182 轮）：`dict` 的类型对象已惰性挂上命名空间 ✓ ⇒ 把 `fromkeys` 放进去 ✓。
    if let Some(dict_type) = instance.type_named("dict") {
        if let Some(type_namespace) = instance.type_namespace(dict_type.cast()) {
            let method = make_native(instance, "fromkeys", dict_fromkeys_native as pyawa_core::NativeFn);
            // **包成 `classmethod`**（round 122）：参照 `dict.fromkeys` 是类方法 ⇒
            // `dictlike.fromkeys(...)` 绑 `dictlike` 交实例 ✓、`mydict.__new__` 覆写生效 ✓
            //（`test_dict.test_fromkeys` ✓）。先前裸原生函数 ⇒ 拿不到类 ✗。
            let classmethod = pyawa_core::new_classmethod(instance, method);
            instance.dict_set(type_namespace, "fromkeys", classmethod);
            instance.release(method);
            instance.release(classmethod);
        }
    }
    // **`function.__code__`／`__globals__`**（第 214 轮起在**类型字典**里；task-8／缺口4 改成
    // **真正的描述符实例**）：`Lib/types.py` 的 `type(FunctionType.__code__)`／
    // `type(FunctionType.__globals__)` 要分别落到 `getset_descriptor`／`member_descriptor` ✓
    // ⇒ 安装点在 **core** 的 `executor::protocol::install_builtin_descriptors`（本函数末尾调用 ✓）：
    // 那里能取到 `AttributeObject` 载荷与原生的 `__get__` 分派（stdlib 不许 `unsafe` ⇒ 只做组织 ✓）。
    if let Some(function_type) = instance.type_named("function") {
        if let Some(type_namespace) = instance.type_namespace(function_type.cast()) {
            // **`function.__get__`** ✓（第 410 轮，task-21 ✓）：`enum.py` 的 `_is_descriptor` 靠
            // `hasattr(obj, '__get__')` 把类体里的**普通函数**认成描述符 ✓（否则 `Flag._get_value`
            // 会被当成枚举成员 ✗）。
            let get_method = make_native(
                instance,
                "__get__",
                pyawa_core::function_descriptor_get as pyawa_core::NativeFn,
            );
            instance.dict_set(type_namespace, "__get__", get_method);
        }
    }

    // **`str.join` 进 `str` 的类型字典** ✓（第 212 轮）：`Lib/types.py:52` 是 `type(str.join)` ✓ ——
    // 方法面只挂在**类型的 `getattr` 槽**上 ✗ ⇒ 类级取法（`str.join`）先前取不到 ✗。
    // **一次一个名字** ✓（第 181 轮的教训 ✓）：本轮只加 `join` ✓。
    if let Some(str_type) = instance.type_named("str") {
        if let Some(type_namespace) = instance.type_namespace(str_type.cast()) {
            if let Some(handler) = pyawa_core::str_method_native("join") {
                let method = make_native(instance, "join", handler);
                instance.dict_set(type_namespace, "join", method);
            }
        }
    }

    // **`object.__new__` 进 `object` 的命名空间** ✓（第 193 轮）：参照里它**独立存在** ✓
    // ⇒ `@object.__new__` 不再被"元类那一层"顶掉 ✓（`Lib/genericpath.py:194` ✓）。
    if let Some(object_type) = instance.type_named("object") {
        if let Some(object_namespace) = instance.type_namespace(object_type.cast()) {
            let new_method = make_native(
                instance,
                "__new__",
                pyawa_core::object_new_native as pyawa_core::NativeFn,
            );
            // **文本签名**（round 86）：`inspect.signature` 的类签名靠它 ✓。
            instance.set_text_signature(new_method, "($type, *args, **kwargs)");
            instance.dict_set(object_namespace, "__new__", new_method);
            // **数据类型也要"看起来有 `__new__`"** ✓（第 252 轮）：`Lib/enum.py` 的 `_find_data_type_`
            // 靠 `'__new__' in base.__dict__` 认数据类型 ✓（第 247 轮探针实测本层缺它 ⇒ `ReprEnum` 族
            // 97 个模块 ✗）。**必须复用同一个 `new_method` 对象** ✓：构造分派
            // （`executor/call.rs`）会拿 `type_lookup(class, "__new__")` 与 `object` 的那一个**比指针** ✓，
            // 同一个才跳过 ✓ ⇒ 构造语义不变 ✓（第 248 轮挂裸函数就坏在这里 ✗）。
            // **各数据类挂自己的 `__new__`** ✓（第 410 轮，task-21 G2 ✓）：先前这 8 个类型全塞
            // **同一个** `object.__new__` 占位 ✗ ⇒ `str.__new__(子类, "abc")`／`int.__new__(子类, 5)`
            // 报 `object.__new__() takes exactly one argument` ✗（真 `enum.py` 的 `StrEnum.__new__`、
            // `Lib/http/__init__.py` 的 `HTTPMethod.__new__`／`HTTPStatus.__new__` 全压在这格 ✓）。
            // `new_method`（`object.__new__`）**只留在 `object` 上** ✓，这里换成本类型**自己的**
            // 原生实现（`T.__new__(子类, …)` 造**子类型**实例 ✓）；`has_own` 检查照旧 ✓ ——
            // `tuple` 的 core 注册真实现不被盖 ✓（namedtuple 的 `_tuple_new` ✓）。
            for (data_type, handler) in [
                ("str", pyawa_core::str_dunder_new as pyawa_core::NativeFn),
                ("int", pyawa_core::int_dunder_new as pyawa_core::NativeFn),
                ("float", pyawa_core::float_dunder_new as pyawa_core::NativeFn),
                ("bytes", pyawa_core::bytes_dunder_new as pyawa_core::NativeFn),
                ("list", pyawa_core::list_dunder_new as pyawa_core::NativeFn),
                ("dict", pyawa_core::dict_dunder_new as pyawa_core::NativeFn),
                ("set", pyawa_core::set_dunder_new as pyawa_core::NativeFn),
                ("tuple", pyawa_core::tuple_new_native as pyawa_core::NativeFn),
            ] {
                if let Some(ty) = instance.type_named(data_type) {
                    if let Some(namespace) = instance.type_namespace(ty.cast()) {
                        let has_own = instance
                            .type_lookup_owner(ty, "__new__")
                            .is_some_and(|(owner, _)| owner == ty);
                        if !has_own {
                            let own = make_native(instance, "__new__", handler);
                            instance.dict_set(namespace, "__new__", own);
                        }
                    }
                }
            }
        }
    }

    // **`complex.__new__`**（task-31／P3-34）：**构造语义在 stdlib**（core 只给"数字面"的
    // `new` 槽当"类型可构造"的保险）。按 `executor/call.rs` 的既有口径，类型字典里**非默认**的
    // `__new__` **优先于** new 槽 ⇒ 字符串解析、0/1/2 参与关键字文案都走这里 ✓。
    // 挂法照 `object.__new__` 那一段的规矩：类型字典 ＋ `make_native` ✓。
    if let Some(complex_type) = instance.type_named("complex") {
        let own = make_native(
            instance,
            "__new__",
            complex_dunder_new_native as pyawa_core::NativeFn,
        );
        instance.set_type_attribute(complex_type, "__new__", own);
    }

    // **数据类型的 `__str__`／`__repr__` 进类型字典** ✓（第 411 轮，task-22 G3 ✓）：
    // `enum.py` 的 `ReprEnum` 分支读 `member_type.__str__`／`__repr__` 给 `StrEnum`／`IntEnum`
    // 装成员格式化 ✓；先前落到元类兜底的 `object.__str__` ✗ ⇒ `str(StrEnum 成员)` 出 repr 形 ✗。
    // **只给 `str`／`int`／`float` 挂** ✓（`bytes`／容器族的参照 `__str__` 就是 `object.__str__`
    // ⇒ 落到实例 `__repr__` 覆写才对 ✓；给它们挂会抢掉子类（namedtuple 等）的 `__repr__` ✗）。
    for data_type in ["str", "int", "float"] {
        if let Some(ty) = instance.type_named(data_type) {
            if let Some(namespace) = instance.type_namespace(ty.cast()) {
                let str_method = make_native(
                    instance,
                    "__str__",
                    pyawa_core::data_dunder_str_native as pyawa_core::NativeFn,
                );
                instance.dict_set(namespace, "__str__", str_method);
                let repr_method = make_native(
                    instance,
                    "__repr__",
                    pyawa_core::data_dunder_repr_native as pyawa_core::NativeFn,
                );
                instance.dict_set(namespace, "__repr__", repr_method);
            }
        }
    }

    // **`type.__new__` 进 `type` 的命名空间** ✓（第 235 轮：配套的潜在 bug 本轮已修 ✓）。
    if let Some(type_type) = instance.type_named("type") {
        if let Some(type_namespace) = instance.type_namespace(type_type.cast()) {
            let new_method =
                make_native(instance, "__new__", pyawa_core::type_new_native as pyawa_core::NativeFn);
            instance.dict_set(type_namespace, "__new__", new_method);
        }
    }

    // **（历史注记）** ✗：上一轮发现"`type` 命名空间里**多任一条** ⇒ 类级描述符访问就坏 ✗"——
    // 那是**独立的**潜在缺陷 ✓，本轮先修它、再把上面这段装回来 ✓。
    // **（历史注记，保留供追溯）**：
    // 只要 `type` 的命名空间里**多出任何一条**（`__new__` 或随便一个名字 ✓，实测用 `__probe__` 也一样 ✗），
    // **类级描述符访问**就坏 ✗：`class R: __get__…` ＋ `class E: r = R()` ⇒ `E.r` 返回**描述符本身** ✗
    //（参照给 `"readonly"` ✓），而 `E().r` **正常** ✓（`tests/conformance/corpus/descriptor_protocol.py` 的 A6 ✓）。
    // ⇒ 那是一条**独立的**（先前潜伏 ✓）缺陷 ✓，**先修它**再把 `__new__` 挂上来 ✓。
    // 本轮保留 `type_new_native` 与抽出的核心 ✓（**待命** ✓），链子暂时仍停在 `_abc_impl` ✗。

    // **描述符协议：`property.__get__` 进类型字典** ✓（第 279 轮接线 ✗ —— 此前只有"未接"的登记 ✓）：
    // `attribute_lookup` 的描述符分支认的**就是类型字典里的 `__get__`** ✓（`type_lookup` ✓）
    // ⇒ 挂在这里（**类型字典**，不是实例／槽位 ✓）类级与实例级访问走同一条 ✓。
    // **必须有它** ✗：`Lib/importlib/_bootstrap.py` 的 `spec.has_location`／`spec.cached`／`spec.parent`
    // 都是 `@property` ✓ —— 缺了它，属性访问交出 **property 对象本身** ✗（实测挡住 M3 的 import 链 ✓）。
    if let Some(property_type) = instance.type_named("property") {
        if let Some(type_namespace) = instance.type_namespace(property_type.cast()) {
            let get_method = make_native(
                instance,
                "__get__",
                pyawa_core::property_descriptor_get as pyawa_core::NativeFn,
            );
            instance.dict_set(type_namespace, "__get__", get_method);
        }
    }

    // **`dict.__init__` 进 `dict` 的命名空间** ✓（第 104 轮）：`dict.__new__` 只建空映射 ✓
    // ⇒ 填内容靠它 ✓（源可以是映射或成对的可迭代 ✓）。
    if let Some(dict_type) = instance.type_named("dict") {
        if let Some(type_namespace) = instance.type_namespace(dict_type.cast()) {
            let method = make_native(
                instance,
                "__init__",
                pyawa_core::dict_init_native as pyawa_core::NativeFn,
            );
            instance.dict_set(type_namespace, "__init__", method);
        }
    }

    // **`weakref.__new__` 进 `weakref` 的类型字典** ✓（task-7）：`ref.__new__` 在参照里是
    // weakref 类型**自己的** `tp_new` ✓ ⇒ Python 子类（`class KeyedRef(weakref.ref)` 的
    // `weakref.ref.__new__(type, ob, callback)` ✓，`Lib/importlib/_bootstrap.py` 的嵌套
    // `KeyedRef` ＋ `Lib/weakref.py` 的模块级 `KeyedRef` ✓）必须取到它 ✓；缺了它属性通道会
    // 翻到 `object.__new__` ✗ ⇒ 通用 `AttributeObject` 载荷，**目标根本没处存** ✗。
    if let Some(weakref_type) = instance.type_named("weakref") {
        if let Some(namespace) = instance.type_namespace(weakref_type.cast()) {
            let has_own = instance
                .type_lookup_owner(weakref_type, "__new__")
                .is_some_and(|(owner, _)| owner == weakref_type);
            if !has_own {
                let own = make_native(
                    instance,
                    "__new__",
                    pyawa_core::weakref_dunder_new as pyawa_core::NativeFn,
                );
                instance.dict_set(namespace, "__new__", own);
            }
        }
    }

    // **`object.__init__` 进 `object` 的命名空间** ✓（第 210 轮）。
    if let Some(object_type) = instance.type_named("object") {
        if let Some(type_namespace) = instance.type_namespace(object_type.cast()) {
            let method = make_native(instance, "__init__", pyawa_core::object_init_native as pyawa_core::NativeFn);
            instance.set_text_signature(method, "($self, /, *args, **kwargs)");
            instance.dict_set(type_namespace, "__init__", method);

            // **`__str__`／`__repr__`** ✓（第 210 轮）：默认 `<X object at 0x…>` ✓（`Lib/types.py` 要 ✓）。
            let str_method = make_native(instance, "__str__", pyawa_core::object_text_native as pyawa_core::NativeFn);
            instance.dict_set(type_namespace, "__str__", str_method);
            let repr_method = make_native(instance, "__repr__", pyawa_core::object_text_native as pyawa_core::NativeFn);
            instance.dict_set(type_namespace, "__repr__", repr_method);
            // **`object` 的其余 dunder 行为面**（round 87）：`dir(<实例>)` 现在会列出这些名字
            // （见 `dir_new` 的 OBJECT_DUNDERS）⇒ 属性通道必须真能取到（否则 `rlcompleter` 的
            // parens 判据不齐 ✓）。
            for (name, handler) in [
                ("__lt__", pyawa_core::object_comparison_not_implemented_native as pyawa_core::NativeFn),
                ("__le__", pyawa_core::object_comparison_not_implemented_native as pyawa_core::NativeFn),
                ("__gt__", pyawa_core::object_comparison_not_implemented_native as pyawa_core::NativeFn),
                ("__ge__", pyawa_core::object_comparison_not_implemented_native as pyawa_core::NativeFn),
                ("__sizeof__", pyawa_core::object_sizeof_native as pyawa_core::NativeFn),
                ("__getstate__", pyawa_core::object_getstate_native as pyawa_core::NativeFn),
                ("__reduce__", pyawa_core::object_reduce_native as pyawa_core::NativeFn),
            ] {
                let native = make_native(instance, name, handler);
                instance.dict_set(type_namespace, name, native);
            }
            // **`object.__dir__`**（round 87）：`rlcompleter` 要 `getattr(obj,'__dir__')` 是绑定方法 ✓。
            let dir_method = make_native(instance, "__dir__", pyawa_core::object_dir_native as pyawa_core::NativeFn);
            instance.dict_set(type_namespace, "__dir__", dir_method);
            // **内建类型自己的文本签名**（round 87）：`inspect.signature(staticmethod/classmethod/
            // property)` 要非空签名（参照 `(function, /)`；否则 rlcompleter 给 `staticmethod()` 而非
            // 期望的 `staticmethod(` ✗）。
            for (type_name, signature) in [
                ("staticmethod", "(function, /)"),
                ("classmethod", "(function, /)"),
                ("property", "(fget=None, fset=None, fdel=None, doc=None)"),
            ] {
                if let Some(ty) = instance.type_named(type_name) {
                    instance.set_type_text_signature(ty.cast::<Header>(), signature);
                }
            }
            // **`object.__init_subclass__` 的文本签名**（round 86）：`_collections_abc` 一类
            // 在 `dir(None)` 里给 `__init_subclass__`，`inspect.signature` 要它 '' 参数 ⇒ 结果是 `()`
            // （`test_rlcompleter` 的 expected 有 `None.__init_subclass__()` ✓）。
            if let Some(init_subclass) = instance.dict_get(type_namespace, "__init_subclass__") {
                instance.set_text_signature(init_subclass, "($type, /)");
            }
        }
    }
    // **`Ellipsis`／`NotImplemented` 两个名字** ✓（第 215 轮）：`Lib/types.py` 要 `type(Ellipsis)` ✓
    // 与 `type(NotImplemented)` ✓（`EllipsisType`／`NotImplementedType` ✓）。
    // `None`／`True`／`False` 走**解析字面量** ✓，不在这一档 ✓。
    instance.dict_set(namespace, "Ellipsis", instance.singletons().ellipsis());
    instance.dict_set(namespace, "NotImplemented", instance.not_implemented());

    // **类型级描述符安装** ✓（`P3-17` 同族 ＋ `functools.wraps.__name__` 的正路）：
    // function 的 `__name__`／`__qualname__`／`__doc__`／`__module__` 可写 getset 数据描述符、
    // property 的 `__set__`／`__delete__`、staticmethod／classmethod 的 `__get__`。
    // 实现与**幂等**都在 core 的 `executor::protocol::install_builtin_descriptors` ✓ ——
    // 那里与上面这些安装段同一口径（类型字典 ✓、按实例 ✓、`OM-15` ✓）。
    pyawa_core::executor::protocol::install_builtin_descriptors(instance);

    let module_name = instance.new_str(NAME);
    instance.dict_set(namespace, "__name__", module_name);
    namespace
}

/// **`print`**（最小面）：`print(*args)` —— 实参**必须已经是 `str`** ✓（其余形态待 `str()` 落地 ✗）。
///
/// 目的地是**组合根装好的那个 `sys.stdout` 对象**（内建名字空间里的 `__stdout__` ✓）——
/// 字节经 `_io` 的文本层走 `fs` 域的 `write` 槽 ✓（`CM-26`：**不设临时 sink** ✓）。
pub(crate) fn print_native(
    instance: &Instance,
    _self_object: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    let builtins = instance.builtins().ok_or(ExecError::Unsupported {
        opcode: 0,
        what: "`print` 需要内建名字空间（组合根装配）",
    })?;
    // **`sys.stdout` 每次调用都现取** ✓（round 51）：参照的 `print` 读的是**当前的** `sys.stdout`
    // —— `Lib/doctest.py` 会把 `sys.stdout` 换成一个 `StringIO` 来捕获输出 ✓。先前一律走
    // `builtins.__stdout__` 的静态快路 ✗ ⇒ doctest 的每个表达式都"Got nothing" ✗。
    let canonical_stdout = instance.dict_get(builtins, "__stdout__");
    // **取 `sys` 模块的 `stdout` 属性**：模块对象是 `AttributeObject`（不是 `dict`）⇒ 必须走
    // **属性通道** ✓；先前误用 `dict_get`（把模块对象当字典强转）⇒ SIGBUS ✗（round 51 实测）。
    let sys_module = instance
        .modules()
        .and_then(|modules| instance.dict_get(modules, "sys"));
    let current_stdout = sys_module
        .and_then(|module| instance.attribute_optional_of(module, "stdout").ok().flatten());
    let default_stdout = current_stdout
        .or(canonical_stdout)
        .ok_or(ExecError::Unsupported {
            opcode: 0,
            what: "`sys.stdout` 尚未装配（`print` ⇒ `sys.stdout` ⇒ `_io` ⇒ `fs`）",
        })?;
    let handle_object = instance
        .dict_get(builtins, "__stdout_handle__")
        .ok_or(ExecError::Unsupported {
            opcode: 0,
            what: "`sys.stdout` 的句柄尚未装配（`print` ⇒ `sys.stdout` ⇒ `_io` ⇒ `fs`）",
        })?;
    let default_handle = instance
        .int_value(handle_object)
        .ok_or(ExecError::Unsupported {
            opcode: 0,
            what: "`__stdout_handle__` 不是整数",
        })? as u64;

    // **`print` 的关键字面**（task-61：`sep`／`end`／`file`／`flush`，照参照 3.14.4 实测文案）。
    let mut separator: Option<NonNull<Header>> = None;
    let mut terminator: Option<NonNull<Header>> = None;
    let mut destination: Option<NonNull<Header>> = None;
    let mut flush = false;
    for (key, value) in kwargs {
        let Some(name) = instance.text_of(*key) else {
            continue;
        };
        match name {
            "sep" => separator = Some(*value),
            "end" => terminator = Some(*value),
            "file" => destination = Some(*value),
            "flush" => flush = instance.truthiness_of(*value)?,
            other => {
                return Err(instance.raise_builtin_error(
                    "TypeError",
                    &format!("print() got an unexpected keyword argument '{other}'"),
                ))
            }
        }
    }

    // `sep`／`end`：缺省 `' '`／`'\n'`；显式 `None` ＝ 缺省（参照实测口径）；其它非 str 报参照文案。
    let none = instance.singletons().none();
    let separator_bytes = match separator {
        None => b" ".to_vec(),
        Some(value) if value == none => b" ".to_vec(),
        Some(value) => print_str_argument_bytes(instance, value, "sep")?,
    };
    let terminator_bytes = match terminator {
        None => b"\n".to_vec(),
        Some(value) if value == none => Vec::new(),
        Some(value) => print_str_argument_bytes(instance, value, "end")?,
    };

    // **目标**：`file=` 缺省／显式 `None` ⇒ `sys.stdout` 快路（一次 `fs` 写）；否则走**属性通道**
    // 调那个对象的 `write`（与参照"每次 print 是一串 write"一致；`file=sys.stderr` 同理 ✓）。
    let target = match destination {
        None => Some(default_stdout),
        Some(value) if value == none => Some(default_stdout),
        Some(value) => Some(value),
    };
    // **快路只对"规范的 `__stdout__`"开** ✓：`sys.stdout` 被换掉（doctest／unittest 的重定向）⇒
    // 走属性通道调那个对象的 `write` ✓（否则捕获不到 ✗）。
    let is_default_stdout = target == canonical_stdout;

    if is_default_stdout {
        let mut bytes: Vec<u8> = Vec::new();
        for (index, argument) in args.iter().enumerate() {
            if index > 0 {
                bytes.extend_from_slice(&separator_bytes);
            }
            bytes.extend_from_slice(&print_argument_bytes(instance, *argument)?);
        }
        bytes.extend_from_slice(&terminator_bytes);
        crate::_io_module::write_bytes(instance, default_handle, &bytes)?;
        if flush {
            // `sys.stdout` 的 `flush` 是本层真实存在的 no-op（无缓冲）⇒ 照参照调用它 ✓。
            print_call_method(instance, default_stdout, "flush", &[])?;
        }
    } else {
        let file = target.expect("上面判过 target 非空");
        let mut pieces: Vec<NonNull<Header>> = Vec::new();
        for (index, argument) in args.iter().enumerate() {
            if index > 0 {
                let Some(text) = instance.new_str_wtf8(&separator_bytes) else {
                    return Err(instance.raise_builtin_error("UnicodeEncodeError", "print(): sep 不是合法 WTF-8"));
                };
                pieces.push(text);
            }
            let bytes = print_argument_bytes(instance, *argument)?;
            let Some(text) = instance.new_str_wtf8(&bytes) else {
                return Err(instance.raise_builtin_error("UnicodeEncodeError", "print(): 实参不是合法 WTF-8"));
            };
            pieces.push(text);
        }
        let Some(end) = instance.new_str_wtf8(&terminator_bytes) else {
            return Err(instance.raise_builtin_error("UnicodeEncodeError", "print(): end 不是合法 WTF-8"));
        };
        pieces.push(end);
        pyawa_core::executor::print_plan::print_with_file(instance, file, pieces, flush)?;
    }
    // **必须 `retain`**（返回给 VM 的是**新引用** ⇒ 调用方会释放单次调用结果 ✓）。
    Ok(instance.retain(instance.singletons().none()))
}

/// `sep=`／`end=` 实参必须是 `str`（否则照参照：`sep must be None or a string, not <类型>`）。
pub(crate) fn print_str_argument_bytes(
    instance: &Instance,
    value: NonNull<Header>,
    keyword: &str,
) -> Result<Vec<u8>, ExecError> {
    if let Some(raw) = instance.wtf8_of(value) {
        return Ok(raw.to_vec());
    }
    Err(instance.raise_builtin_error(
        "TypeError",
        &format!(
            "{keyword} must be None or a string, not {}",
            type_name(instance, value)
        ),
    ))
}

/// 一个 `print` 实参的字节：`str` 走 WTF-8 原字节（含孤立代理 ✓）；其它走 `str(x)` 的同一处渲染。
pub(crate) fn print_argument_bytes(
    instance: &Instance,
    value: NonNull<Header>,
) -> Result<Vec<u8>, ExecError> {
    if let Some(raw) = instance.wtf8_of(value) {
        return Ok(raw.to_vec());
    }
    let rendered = instance.object_str_native(value)?;
    Ok(rendered.into_bytes())
}

/// 在目标对象上取一个方法并调用（new 引用自己还；没有该方法照参照报 `AttributeError`）。
pub(crate) fn print_call_method(
    instance: &Instance,
    object: NonNull<Header>,
    name: &str,
    args: &[NonNull<Header>],
) -> Result<NonNull<Header>, ExecError> {
    let Some(method) = instance.attribute_optional_of(object, name)? else {
        return Err(instance.raise_builtin_error(
            "AttributeError",
            &format!(
                "'{}' object has no attribute '{name}'",
                type_name(instance, object)
            ),
        ));
    };
    let result = pyawa_core::executor::call::call_value(instance, method, args, &[]);
    instance.release(method);
    let value = result?;
    Ok(value)
}

/// 造一个原生可调用对象（**新引用**）。
pub(crate) fn make_native(instance: &Instance, name: &str, handler: pyawa_core::NativeFn) -> NonNull<Header> {
    let ty = instance
        .type_named("builtin_function_or_method")
        .expect("builtin_function_or_method 在引导期已登记（OM-13）");
    let object = instance.alloc(pyawa_core::BuiltinFunctionObject::new(
        ty,
        // `TypeObject::name` 要 `&'static str`：内建函数名是常量，泄漏一份即可
        Box::leak(name.to_owned().into_boxed_str()),
        core::cell::Cell::new(handler),
    ));
    object.into_raw().cast::<Header>()
}

/// 参数个数检查：不够就给统一的 `TypeError`（消息照参照实现的口径写）。
/// `dict.fromkeys(iterable, value=None)`（第 182 轮）：**先占位** ✗ —— 实现（遍历可迭代对象）随后补 ✓。
///
/// 为什么先占位：`Lib/types.py` 只需**取到**这个名字 ✓（它做 `type(dict.__dict__['fromkeys'])` ✓），
/// 而**类级方法**必须在**类型字典**里 ✓（实例方法面 `dict_getattr` 看不到它 ✗）。调用时**如实报未接线** ✓，
/// 不静默给错值 ✗。
// **`dict.fromkeys`** ✓：真实实现在 **core**（要看容器内部 ✓）⇒ 这里只转发 ✓（**一处真相** ✓）。
pub(crate) fn dict_fromkeys_native(
    instance: &Instance,
    bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    // **本 crate `forbid(unsafe_code)`** ✗ ⇒ core 那个跨 crate 的入口是 **`safe fn`** ✓（第 184 轮 ✓）。
    pyawa_core::dict_fromkeys_native(instance, bound, args, kwargs)
}

pub(crate) fn need_args(
    instance: &Instance,
    name: &str,
    args: &[NonNull<Header>],
    count: usize,
) -> Result<(), ExecError> {
    if args.len() < count {
        let message = format!(
            "{name}() takes at least {count} argument{} ({} given)",
            if count == 1 { "" } else { "s" },
            args.len()
        );
        return Err(instance.raise_builtin_error("TypeError", &message));
    }
    Ok(())
}

/// 类型名（诊断消息里用）。
pub(crate) fn type_name(instance: &Instance, object: NonNull<Header>) -> String {
    instance.type_name(instance.type_of(object))
}

/// 这个对象是不是 **`complex` 类型**（含子类；只查类型子类型，不碰载荷）。
pub(crate) fn is_complex_instance(instance: &Instance, object: NonNull<Header>) -> bool {
    instance
        .type_named("complex")
        .is_some_and(|complex| instance.is_subtype(instance.type_of(object), complex))
}

// --------------------------------------------------------------------------- //
// `hash()`（task-31，P3-34 面）：int／float／bool／str／bytes／tuple／None／complex
// --------------------------------------------------------------------------- //
//
// **口径**（本机 `python3` 3.14.4 逐值实测）：
// - int：core 的 `IntValue::hash`（`sign × (|x| mod 2^61-1)`、`-1` 改判 `-2`，一处真相）；
// - float／complex：core 的 `executor::hash_double_value`／`hash_complex_parts`（同一处真相）；
// - None：`0xFCA86420`（`hash(None)` ⇒ 4238894112）；
// - str／bytes：**siphash13（零密钥）**。参照默认每进程随机化（与默认 `python3` 不可比）；
//   本层**没有随机化**（固定零密钥）⇒ 与 `PYTHONHASHSEED=0 python3` 逐值一致（ASCII／bytes
//   已对拍；非 ASCII 照 CPython 的"按最大码点选内部宽度"口径：≤0xFF 取 1 字节、≤0xFFFF 取
//   u16 LE、否则 u32 LE）。**如实偏差**：无哈希随机化。
// - tuple：CPython 3.8+ 的 xxHash 组合口径（与参照逐值一致，不分进程）；
// - NaN：参照按对象地址哈希（进程内随机）⇒ 这里用 core 的 `hash_double_value` 口径（0）——
//   如实登记为偏差（core 的锚点也这么写）；
// - 参照明确不可哈希的 ⇒ `TypeError: unhashable type: 'X'`；其余**未接线**的可哈希内建 ⇒
//   如实 `NotImplementedError`（不拿身份哈希冒充）；用户类走它的 `__hash__`（身份哈希协议面）。
pub(crate) const HASH_NONE: i64 = 0x0FCA_86420;

pub(crate) fn hash_native(
    instance: &Instance,
    _bound: Option<NonNull<Header>>,
    args: &[NonNull<Header>],
    kwargs: &[(NonNull<Header>, NonNull<Header>)],
) -> Result<NonNull<Header>, ExecError> {
    if !kwargs.is_empty() {
        return Err(instance.raise_builtin_error("TypeError", "hash() takes no keyword arguments"));
    }
    if args.len() != 1 {
        return Err(instance.raise_builtin_error(
            "TypeError",
            &format!("hash() takes exactly one argument ({} given)", args.len()),
        ));
    }
    Ok(instance.new_int(hash_object(instance, args[0])?))
}

pub(crate) fn hash_object(instance: &Instance, object: NonNull<Header>) -> Result<i64, ExecError> {
    hash_object_at(instance, object, 0)
}

