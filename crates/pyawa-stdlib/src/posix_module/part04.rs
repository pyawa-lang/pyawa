// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 建 `posix` 模块的命名空间（**新引用** 的 `dict`）。
pub fn build(instance: &Instance) -> NonNull<Header> {
    let namespace = instance.new_dict();
    // **`_exit`** ✓（第 188 轮）：`os.py` 导入它 ✓（`__all__` 仍为空 ✓ ⇒ `import *` 不导它 ✓，与参照一致 ✓）。
    let exit_fn = crate::builtins_module::make_native(
        instance,
        "_exit",
        exit_native as pyawa_core::NativeFn,
    );
    instance.dict_set(namespace, "_exit", exit_fn);
    // **函数面**（第 204 轮起逐条落地 ✓）：`stat` 是 `Lib/os.py:148` 点名要的第一个 ✓。
    let stat_fn = crate::builtins_module::make_native(instance, "stat", stat_native as pyawa_core::NativeFn);
    instance.dict_set(namespace, "stat", stat_fn);
    // `lstat`／`fstat` 与它**同源** ✓（provider 的同一个槽 ✓）：先各自给一份 ✓。
    let lstat_fn = crate::builtins_module::make_native(instance, "lstat", lstat_native as pyawa_core::NativeFn);
    instance.dict_set(namespace, "lstat", lstat_fn);
    // **`stat_result`** ✓（第 722 轮）：`Lib/shutil.py:659` 要 `os.stat_result` ✓
    //（`os.py:55` 的 `from posix import *` 靠 `__all__` 带过去 ✓）。
    let stat_result = stat_result_type(instance);
    instance.dict_set(namespace, "stat_result", stat_result.cast::<Header>());
    // **`terminal_size`／`get_terminal_size`** ✓（task-8）：`Lib/shutil.py:1548` 与
    // `Lib/argparse.py:190` 的终端宽度探测（`os.py:55` 的 `from posix import *` 靠 `__all__` 带过去 ✓）。
    let terminal_size = crate::builtins_module::make_native(
        instance,
        "terminal_size",
        terminal_size_native as pyawa_core::NativeFn,
    );
    instance.dict_set(namespace, "terminal_size", terminal_size);
    let get_terminal_size = crate::builtins_module::make_native(
        instance,
        "get_terminal_size",
        get_terminal_size_native as pyawa_core::NativeFn,
    );
    instance.dict_set(namespace, "get_terminal_size", get_terminal_size);
    for (name, handler) in [
        ("open", open_native as pyawa_core::NativeFn),
        ("close", close_native as pyawa_core::NativeFn),
        // **`T-CP-3` 的 `fd` 面**（round 11）：`os.dup`／`os.dup2` 走实例能力表（`CP-31` 的表项复制 ✓）。
        ("dup", dup_native as pyawa_core::NativeFn),
        ("dup2", dup2_native as pyawa_core::NativeFn),
        ("read", read_native as pyawa_core::NativeFn),
        ("write", write_native as pyawa_core::NativeFn),
        ("unlink", unlink_native as pyawa_core::NativeFn),
        // **`remove` 是 `unlink` 的别名** ✓（task-1 第 2 格）：参照 `posix` 里两者就是同一条
        // `unlink(2)` 包装 ✓ —— `Lib/importlib/resources/_common.py:128` 的
        // `@contextlib.contextmanager def _tempfile(..., _os_remove=os.remove, ...)` 在**导入期**
        // 求值这个仅关键字默认值 ✓ ⇒ 缺名就 `AttributeError: 'module' object has no attribute 'remove'`
        // （实测：`hasattr(os, "remove")` False、`unlink` True ✓）。
        ("remove", unlink_native as pyawa_core::NativeFn),
        ("rmdir", rmdir_native as pyawa_core::NativeFn),
        // **P3-40**：目录创建（带 mode）＋管道（两个真 fd，CP-31 的表下标）。
        ("mkdir", mkdir_native as pyawa_core::NativeFn),
        ("pipe", pipe_native as pyawa_core::NativeFn),
        ("urandom", urandom_native as pyawa_core::NativeFn),
        ("getpid", getpid_native as pyawa_core::NativeFn),
        // **task-10**：`sysconfig` 族的 import 闸（`getcwd` 经 `posixpath.realpath` 隐式要 ✓）＋
        // `test.support` 链的模块级 `SAVEDCWD = os.getcwd()` ✓；`readlink` 同理（`realpath` ✓）。
        ("getcwd", getcwd_native as pyawa_core::NativeFn),
        // **`os.chdir`**（round 91）：实例 cwd（`CP-22`）；`test.support` 的 `os_helper` 一族要靠它 ✓。
        ("chdir", chdir_native as pyawa_core::NativeFn),
        // **`os.fstat`**（round 91）：fd 版 stat_result（`test_bufio` 钉住 ✓）。
        ("fstat", fstat_native as pyawa_core::NativeFn),
        // **`os.environ` 的写路径**（round 92）：`Lib/os.py` 的 `_Environ` 直接调它们 ✓。
        ("putenv", putenv_native as pyawa_core::NativeFn),
        // **`os.isatty`**（round 92）：`_colorize`／`test.support` 要 ✓。
        ("isatty", isatty_native as pyawa_core::NativeFn),
        // **`os.scandir`**（round 93）：`shutil.rmtree`／`glob`／`tempfile` 一族 ✓。
        ("scandir", scandir_native as pyawa_core::NativeFn),
        // **`os.chmod`**（round 97）：走 `fs` 的 `chmod` 槽 ✓。
        ("chmod", chmod_native as pyawa_core::NativeFn),
        // **`os.utime`**（round 107）：走 `fs` 的 `utime` 槽 ✓。
        ("utime", utime_native as pyawa_core::NativeFn),
        ("unsetenv", unsetenv_native as pyawa_core::NativeFn),
        ("getcwdb", getcwdb_native as pyawa_core::NativeFn),
        ("readlink", readlink_native as pyawa_core::NativeFn),
        // **P3-38 S3b-2**：路径面（真文件、含非 UTF-8 文件名）✓
        ("listdir", listdir_native as pyawa_core::NativeFn),
        ("rename", rename_native as pyawa_core::NativeFn),
        ("symlink", symlink_native as pyawa_core::NativeFn),
        ("access", access_native as pyawa_core::NativeFn),
        // **task-15**：`subprocess.py` 的 `_del_safe` 类体在导入期**绑定**这一族 ✓
        // （`waitpid` 调用期如实报未接线；另外三个是纯宏逻辑真实现 ✓）。
        ("waitpid", waitpid_native as pyawa_core::NativeFn),
        ("waitstatus_to_exitcode", waitstatus_to_exitcode_native as pyawa_core::NativeFn),
        ("WIFSTOPPED", wifstopped_native as pyawa_core::NativeFn),
        ("WSTOPSIG", wstopsig_native as pyawa_core::NativeFn),
    ] {
        let native = crate::builtins_module::make_native(instance, name, handler);
        instance.dict_set(namespace, name, native);
    }
    // **POSIX 访问模式常量** ✓（第 722 轮）：`Lib/shutil.py:1575` 的
    // `def which(cmd, mode=os.F_OK | os.X_OK, ...)` 在**def 时**就求值 ✓ ⇒ 名字必须在 ✓。
    for (name, value) in [("F_OK", 0i64), ("X_OK", 1), ("W_OK", 2), ("R_OK", 4)] {
        let constant = instance.new_int(value);
        instance.dict_set(namespace, name, constant);
    }
    // **`open(2)` 的标志位** ✓（第 722 轮）：`Lib/tempfile.py:52` 的
    // `_text_openflags = _os.O_RDWR | _os.O_CREAT | _os.O_EXCL` 在**导入期**就求值 ✓
    // ⇒ 名字必须在 ✓。值取 **Linux／POSIX** 的真实取值 ✓（`fs` provider 直接把它们交给 `open(2)` ✓）。
    for (name, value) in [
        ("O_RDONLY", 0i64),
        ("O_WRONLY", 1),
        ("O_RDWR", 2),
        ("O_CREAT", 0o100),
        ("O_EXCL", 0o200),
        ("O_TRUNC", 0o1000),
        ("O_APPEND", 0o2000),
        ("O_NONBLOCK", 0o4000),
        ("O_DIRECTORY", 0o200000),
        ("O_NOFOLLOW", 0o400000),
        ("O_CLOEXEC", 0o2000000),
        ("O_TMPFILE", 0o20200000),
    ] {
        let constant = instance.new_int(value);
        instance.dict_set(namespace, name, constant);
    }
    // **等待状态常量**（task-15 ✓）：`subprocess.py` 的 `_del_safe.WNOHANG` 导入期读 ✓。
    instance.dict_set(namespace, "WNOHANG", instance.new_int(WNOHANG));
    // **`__all__` 跟着函数面走** ✓：`os.py:55` 的 `from posix import *` 读的就是它 ✓
    //（之前是**空表** ✗ —— 如实记了"函数面未落地" ✓ ⇒ 现在有一条就列一条 ✓）。
    let mut exports_items: Vec<core::ptr::NonNull<Header>> = vec![
        instance.new_str("stat"),
        instance.new_str("lstat"),
        instance.new_str("stat_result"),
        // **task-8**：`shutil.get_terminal_size()` 的底座（`os.py:55` 的 `from posix import *`）✓
        instance.new_str("terminal_size"),
        instance.new_str("get_terminal_size"),
        instance.new_str("open"),
        instance.new_str("close"),
        instance.new_str("dup"),
        instance.new_str("dup2"),
        instance.new_str("read"),
        instance.new_str("write"),
        instance.new_str("unlink"),
        instance.new_str("remove"),
        instance.new_str("rmdir"),
        instance.new_str("mkdir"),
        instance.new_str("pipe"),
        instance.new_str("urandom"),
        instance.new_str("getpid"),
        instance.new_str("getcwd"),
        instance.new_str("getcwdb"),
        instance.new_str("chdir"),
        instance.new_str("fstat"),
        instance.new_str("putenv"),
        instance.new_str("isatty"),
        instance.new_str("scandir"),
        instance.new_str("chmod"),
        instance.new_str("utime"),
        instance.new_str("DirEntry"),
        instance.new_str("ScandirIterator"),
        instance.new_str("unsetenv"),
        instance.new_str("readlink"),
        instance.new_str("listdir"),
        instance.new_str("rename"),
        instance.new_str("symlink"),
        instance.new_str("access"),
        instance.new_str("environ"),
        instance.new_str("cpu_count"),
        // **task-26 顺带**：`asyncio/selector_events.py` 的模块级 `os.sysconf('SC_IOV_MAX')`
        // 走 `os.py:55` 的 `from posix import *` ⇒ 名字必须列进 `__all__` ✓（本层 `posix.__all__`
        // 是"函数面清单" ✓，漏一条就进不了 `os` ✓）。
        instance.new_str("sysconf"),
        instance.new_str("F_OK"),
        instance.new_str("X_OK"),
        instance.new_str("W_OK"),
        instance.new_str("R_OK"),
        instance.new_str("O_RDONLY"),
        instance.new_str("O_WRONLY"),
        instance.new_str("O_RDWR"),
        instance.new_str("O_CREAT"),
        instance.new_str("O_EXCL"),
        instance.new_str("O_TRUNC"),
        instance.new_str("O_APPEND"),
        instance.new_str("O_NONBLOCK"),
        instance.new_str("O_DIRECTORY"),
        instance.new_str("O_NOFOLLOW"),
        instance.new_str("O_CLOEXEC"),
        instance.new_str("O_TMPFILE"),
        // **task-15**：`subprocess.py` 导入期要的 `waitpid` 一族（`os.py:55` 的 `from posix import *`）✓
        instance.new_str("waitpid"),
        instance.new_str("waitstatus_to_exitcode"),
        instance.new_str("WIFSTOPPED"),
        instance.new_str("WSTOPSIG"),
        instance.new_str("WNOHANG"),
    ];
    // **Windows 面**（`W6`）：CPython 的 `nt` 没有 `sysconf`（`os.sysconf` 是 Unix-only）⇒
    // 从导出表摘掉；`Lib/asyncio/selector_events.py` 的 `hasattr` 分支才与参照一致（Linux 不动）。
    if cfg!(windows) {
        exports_items.retain(|item| instance.text_of(*item) != Some("sysconf"));
    }
    let exports = instance.new_list(exports_items);
    // **`os.DirEntry`／`os.ScandirIterator` 类型对象**（round 95）：`Lib/filecmp.py` 用
    // `isinstance(entry, os.DirEntry)`（`os.DirEntry` 必须是**模块属性** ✓）；参照的 `os.__all__`
    // 也含这两个名字 ✓。类型在首次 `scandir` 时建（这里先建好并导出 ✓）。
    let dir_entry_type = scandir_type(instance, "os.DirEntry");
    instance.dict_set(namespace, "DirEntry", dir_entry_type.cast::<Header>());
    let scandir_iterator_type = scandir_type(instance, "os.ScandirIterator");
    instance.dict_set(namespace, "ScandirIterator", scandir_iterator_type.cast::<Header>());
    instance.dict_set(namespace, "__all__", exports);
    // **`_have_functions`** ✓（第 188 轮）：`os.py` 一导入就**扫这个表** ✓（用来决定
    // `supports_follow_symlinks` 一族 ✓）。**如实说** ✗：本层还没实现那些可选能力 ✓ ⇒ 给**空表** ✓
    //（语义上就是"一个都不支持" ✓，比编造一串名字**诚实** ✓）。
    // **`_have_functions` 真名**（round 109）：`Lib/os.py` 用 `HAVE_LSTAT`／`HAVE_LUTIMES` 等名字
    // 算出 `os.supports_follow_symlinks` ✓ —— 先前给空表 ✗ ⇒ `shutil.copystat` 的
    // `if fn in os.supports_follow_symlinks` 全不成立 ⇒ 回退到 `_nop`（返回 None）✗ ⇒
    // `AttributeError: 'NoneType' object has no attribute 'st_mode'` ✗。只列**真支持**的：
    // `stat`（follow_symlinks=False 已接线 ✓）与 `utime`（接受该 kw ✓，语义见台账）。
    let have_functions = instance.new_list(
        ["HAVE_LSTAT", "HAVE_FSTATAT", "HAVE_LUTIMES", "HAVE_UTIMENSAT"]
            .iter()
            .map(|name| instance.new_str(name))
            .collect(),
    );
    instance.dict_set(namespace, "_have_functions", have_functions);
    // **`_create_environ`** ✓（第 195 轮）：`os.py` 一导入就调它 ✓。
    // **`posix.environ`** ✓（第 268 轮）：`Lib/os.py` 里 `data = environ` 读的是 `from posix import *`
    // 那个 `environ` ✓ —— 与 `_create_environ` **同一处真相** ✓（本进程的环境 ✓，`std::env::vars` ✓）。
    // **同 `_create_environ`：bytes → bytes** ✓（`os.environb` 的底子 ✓；`os.environ` 由它解码 ✓）。
    let environ = instance.new_dict();
    for (key, value) in environ_pairs() {
        let key_object = instance.new_bytes(&key);
        let value_object = instance.new_bytes(&value);
        instance.dict_insert_raw(environ, key_object, value_object);
    }
    instance.dict_set(namespace, "environ", environ);
    let cpu_count =
        crate::builtins_module::make_native(instance, "cpu_count", cpu_count_native as pyawa_core::NativeFn);
    instance.dict_set(namespace, "cpu_count", cpu_count);
    if !cfg!(windows) {
        let sysconf = crate::builtins_module::make_native(
            instance,
            "sysconf",
            sysconf_native as pyawa_core::NativeFn,
        );
        instance.dict_set(namespace, "sysconf", sysconf);
    }
    let create_environ = crate::builtins_module::make_native(
        instance,
        "_create_environ",
        create_environ_native as pyawa_core::NativeFn,
    );
    instance.dict_set(namespace, "_create_environ", create_environ);
    // **`_path_splitroot_ex`** ✓（第 195 轮）：`posixpath.py` 一导入就 `from posix import` 它 ✓。
    let splitroot = crate::builtins_module::make_native(
        instance,
        "_path_splitroot_ex",
        path_splitroot_native as pyawa_core::NativeFn,
    );
    instance.dict_set(namespace, "_path_splitroot_ex", splitroot);
    // **`_path_normpath`** ✓（第 195 轮）。
    let normpath = crate::builtins_module::make_native(
        instance,
        "_path_normpath",
        path_normpath_native as pyawa_core::NativeFn,
    );
    instance.dict_set(namespace, "_path_normpath", normpath);
    // **`__all__` 只有一份** ✓（task-10 修 ✗）：这里原先还有一段"现阶段为空"的**陈旧覆盖** ——
    // 它把上面那份按函数面写的 `__all__` **整个冲掉** ✗（实测 `posix.__all__` 一直是 `[]` ✓）。
    // `from posix import *` 在本层**不看 `__all__`**（按"非下划线名字"导 ✓）所以一直没露出来，
    // 但 `os.__all__.extend(_get_exports_list(posix))` 读的是它 ⇒ **一处真相**：留上面那份 ✓。
    let module_name = instance.new_str(NAME);
    instance.dict_set(namespace, "__name__", module_name);
    namespace
}
