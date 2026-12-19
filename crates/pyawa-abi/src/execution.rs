// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 读宿主的 `pa_options`（`AB-61`；有界读，`AB-43` 的惯例）。
///
/// - `NULL` ⇒ `Some((浅层, 0))`——`AB-61` 明写允许不传，`NULL` 只能是**默认**（浅层 ＋ 默认优化级）
/// - `size` 盖不住这两个字段、`check_tier` 不是 `0`／`1`、优化级超出 `u8` ⇒ `None`
///   （宿主用法错误 ⇒ 调用点返 `PA_ERR_INVALID`；**禁止**静默降级）
///
/// # Safety
///
/// `options` 要么是 `NULL`，要么指向一块至少 `size_of::<usize>()` 字节可读的内存。
pub(crate) unsafe fn read_options(options: *const pa_options) -> Option<(CheckTier, u8)> {
    if options.is_null() {
        return Some((CheckTier::Shallow, 0));
    }
    // SAFETY: 调用方保证至少能读 `size` 字段。
    let declared = unsafe { core::ptr::read_unaligned(core::ptr::addr_of!((*options).size)) };
    let limit = declared.min(core::mem::size_of::<pa_options>());
    let optimization_offset = core::mem::offset_of!(pa_options, optimization);
    if limit < optimization_offset + core::mem::size_of::<u32>() {
        // `check_tier` 在 `optimization` 之前、宽度相同 ⇒ 盖得住后者就盖得住前者
        return None;
    }
    // SAFETY: 两个偏移都落在宿主声明的尺寸内（上面已查 `limit`）。
    let raw_tier = unsafe { core::ptr::read_unaligned(core::ptr::addr_of!((*options).check_tier)) };
    let raw_optimization =
        unsafe { core::ptr::read_unaligned(core::ptr::addr_of!((*options).optimization)) };
    let check_tier = match raw_tier {
        0 => CheckTier::Shallow,
        1 => CheckTier::Deep,
        _ => return None,
    };
    // `IM-19` 的头部字段是 1 字节 ⇒ 超出 `u8` 的值本层收不了（如实报用法错误，不截断）
    let optimization = u8::try_from(raw_optimization).ok()?;
    Some((check_tier, optimization))
}

/// `pa_exec_string(st, src, len, chunkname, mode, options)`：执行一段源码
/// （`§15.3`，栈契约 `—`）。
///
/// `mode` **显式必填、无默认**（`AB-7`）：`"python"`／`"pyawa"`；其余（含空串与 `NULL`）⇒
/// `PA_ERR_INVALID`（`AB-60`）。源码解析失败 ⇒ `PA_ERR_SYNTAX`，宿主据此分辨"传错参数"与
/// "脚本自己有问题"。
///
/// `options`（`AB-61`）**可传 `NULL`**——`NULL` ＝ `TS-31` 的默认档（浅层）＋ 默认优化级；
/// 传了就以宿主给的**检查档位**（深层会按 `BC-25` ②发边界检查）与**优化级**（`IM-19`；
/// 本层没有优化器 ⇒ 目前不改发射）编译。
///
/// 模块顶层在**本实例的全局命名空间**里跑（与 `pa_getglobal`／`pa_setglobal`／`pa_register`
/// 同一份）⇒ 脚本能调到 `pa_register` 注入的宿主函数，结果用 `pa_getglobal` 取回。
/// 执行结果**不进栈**（`§15.3` 的栈契约是 `—`）；失败时错误信息经 `pa_errmsg` 取（`AB-48`）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针；`source`／`chunkname`／`mode` 要么 `NULL`，
/// 要么按各自契约指向可读内存（`len < 0` ⇒ `source` 须 NUL 结尾）；`options` 要么 `NULL`、
/// 要么指向至少 `size_of::<usize>()` 字节可读的 [`pa_options`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_exec_string(
    state: *mut pa_state,
    source: *const c_char,
    length: isize,
    chunkname: *const c_char,
    mode: *const c_char,
    options: *const pa_options,
) -> i32 {
    install_panic_hook();
    let _ = take_panic_text();
    let outcome = boundary(|| {
        let state = state_or!(state);
        state.exec_serial = state.exec_serial.wrapping_add(1);
        // `AB-61`：编译输入经 pa_options 过界（NULL ⇒ 浅层 ＋ 默认优化级）
        // SAFETY: 调用方按 read_options 的契约给出 options。
        let Some((check_tier, optimization)) = (unsafe { read_options(options) }) else {
            state.set_message(
                "pa_options 不合法：size 盖不住字段、check_tier 不是 0／1，或优化级超出 u8（`AB-61`）",
            );
            return status::PA_ERR_INVALID;
        };
        // `AB-60`：mode 显式必填、无默认；只认两个全串，禁止从路径后缀或内容推断
        // SAFETY: 调用方保证 mode 要么是 NULL、要么 NUL 结尾。
        let mode_text = unsafe { host::read_c_string(mode, 4096) };
        let Some(compile_mode) = mode_text.as_deref().and_then(exec_mode) else {
            state.set_message(&format!(
                "mode 不合法：{}（`AB-60`：只认 \"python\" 与 \"pyawa\"，全串、大小写敏感）",
                mode_text.as_deref().unwrap_or("NULL")
            ));
            return status::PA_ERR_INVALID;
        };
        // SAFETY: 调用方按 read_source 的契约给出 source／length。
        let Some(source_text) = (unsafe { read_source(source, length) }) else {
            state.set_message("源代码不合法：NULL 配正长度，或不是合法 UTF-8（宿主用法错误）");
            return status::PA_ERR_INVALID;
        };
        // `chunkname` 当前还不进产物（`compile` 的注）；空／缺省时取一个可辨识的名字
        // SAFETY: 调用方保证 chunkname 要么是 NULL、要么 NUL 结尾。
        let chunk = unsafe { host::read_c_string(chunkname, 4096) }
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "<string>".to_owned());
        let host_signatures = compiled_host_signatures(state);
        let unit = match compile_with_host_functions(
            &source_text,
            &chunk,
            compile_mode,
            check_tier,
            optimization,
            &host_signatures,
        ) {
            Ok(unit) => unit,
            Err(CompileError::Syntax(message)) => {
                state.set_message(&message);
                return status::PA_ERR_SYNTAX;
            }
            Err(CompileError::Unsupported(message)) => {
                state.set_message(&message);
                return status::PA_ERR_NOTIMPLEMENTED;
            }
            // `AB-20`：`PA_ERR_SYNTAX` 的语义就是"**编译期**错误"（不是"语法"二字面）；
            // `TS-47` 的静态类型错属于同一档：宿主拿消息、脚本没起来。
            Err(CompileError::TypeAssignment(message)) => {
                state.set_message(&message);
                return status::PA_ERR_SYNTAX;
            }
            // 编译期栈预算超限（深嵌套源码）：同样属 `AB-20` 的"编译期错误"档；消息是参照的
            // `Parser stack overflowed - Python source too complex to parse` 文案。
            Err(CompileError::Memory(message)) => {
                state.set_message(&message);
                return status::PA_ERR_SYNTAX;
            }
        };
        let Some(frame_type) = state.instance.type_named("frame") else {
            state.set_message("引导期没有登记 frame 类型（内部缺陷）");
            return status::PA_ERR_RUNTIME;
        };
        // 脚本语义：跑之前把 `__name__` 补上（宿主绑过就不动它）
        ensure_module_name(state);
        // **`sys.modules["__main__"]`** ✓（task-20 第 2 轮）
        install_main_module(state);
        // `co_filename`：显式设置过（CLI）就用它；否则**参照口径**＝`compile(source, filename, …)`
        // 里的 `filename` 参数（本 ABI 的 `chunkname` ✓）⇒ `<string>` 一族 ✓。
        let code = match state.program_filename.as_deref() {
            Some(filename) => pyawa_core::compile::instantiate_named(&state.instance, &unit, filename),
            None => pyawa_core::compile::instantiate_named(&state.instance, &unit, &chunk),
        };
        let namespace = state.globals;
        // 帧接手**一份新引用**（`Frame::for_code_with_namespace` 的口径）
        // SAFETY: namespace 由本状态持有，存活。
        unsafe { state.instance.incref_object(namespace.as_ptr()) };
        let frame = state
            .instance
            .alloc(Frame::for_code_with_namespace(frame_type, &code, namespace));
        // 先把（状态码, 诊断文本）定成不借本状态的值，再收掉帧与 code 的借用
        let (code_status, message) = match pyawa_core::execute(&state.instance, &frame) {
            Ok(_) => (status::PA_OK, None),
            Err(ExecError::Raised { exception }) => {
                let message = Some(exception_message(&state.instance, exception.get()));
                // **归还异常引用**（round 81）：见 `pyawa_core::RaiseRef::discard`（RAII，阶段 2/A）✓。
                // **`SystemExit` 不能丢** ✗：宿主之后按它决定进程退出码／stderr 文本
                //（`uncaught_system_exit` 读 `pending_exception` ✓）。
                // SAFETY: exception 是存活对象；类型查表都在本实例内 ✓。
                let raised_type = unsafe { exception.get().as_ref() }.ty();
                let is_system_exit = state
                    .instance
                    .type_named("SystemExit")
                    .is_some_and(|base| state.instance.is_subtype(raised_type, base));
                if is_system_exit {
                    // **保留 `pending` 槽**（CLI 还要读它决定退出码），只归还 `Err` 那份。
                    exception.release_keeping_pending();
                } else {
                    // RAII：还 `Err` 那份；`pending` 槽若仍是它则清槽（同旧 `discard_raised`）。
                    exception.discard();
                }
                (status::PA_ERR_RUNTIME, message)
            }
            Err(ExecError::Interrupted) => (status::PA_ERR_INTERRUPT, None),
            Err(error) => (exec_error_status(&error), Some(exec_error_text(&error))),
        };
        drop(frame);
        drop(code);
        // 成功也清掉旧信息：`AB-48` 的借用禁止在后续调用之后继续用，留着会看错
        state.message = message.and_then(|text| CString::new(text.replace('\0', " ")).ok());
        code_status
    });
    // **"状态非 OK 却没有任何消息"这一格，用 panic 文本回填**（第 327 轮）：`boundary` 把 panic
    // 折成 `PA_ERR_RUNTIME` 时不会给消息 ✗ ⇒ 宿主只看到"状态 1、空消息" ✓。这里**按次**回填 ✓
    // （进函数时已清槽 ✓），于是"内部缺陷"至少能带上一句**具体是哪一处 panic** ✓。
    // **只要这一趟记到了 panic，就把它（含位置）附到消息上**（第 329 轮）：先前只在"消息为空"时
    // 回填 ✗ ⇒ 那些**已经带了别的文本**的失败看不到 panic 位置 ✗（实测 `RefCell already mutably
    // borrowed` 就属于这种 ✓）。附在**原消息之后**，不改动原有语义 ✓。
    if let Some(text) = take_panic_text() {
        let text = text.replace('\0', " ");
        if let Some(state) = unsafe { state.as_mut() } {
            let merged = match &state.message {
                Some(existing) => format!(
                    "{}（内部 panic：{}）",
                    existing.to_string_lossy(),
                    text
                ),
                None => format!("内部 panic：{}", text),
            };
            state.message = CString::new(merged).ok();
        }
    }
    outcome
}

/// **`§15.3`** `pa_exec_file(st, path, mode, opts)`：执行文件（源经 **`fs` 域**读入，`IM-15`）。
///
/// - 宿主注册了 `fs` 域（或使用电池版 `paL_newstate`）⇒ 读文件 → 复用 `pa_exec_string` 的
///   编译/执行路径（`mode`/`opts` 语义同 `AB-60`/`AB-61`）；
/// - **没有能力提供者**（最小 ABI 产物，宿主 `capabilities=NULL`）⇒ 如实 `PA_ERR_NOTIMPLEMENTED`
///   （`AB-22`：这是"该嵌入没提供"而不是文件错误）；
/// - 机器错误（ENOENT 等）⇒ `PA_ERR_RUNTIME` 并把 `errno` 写进 `pa_errmsg`（`AB-48`）。
///
/// # Safety
///
/// `state`／`path`／`mode` 按 `AB-57`／`AB-60` 契约；`options` 按 `AB-61`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_exec_file(
    state: *mut pa_state,
    path: *const c_char,
    mode: *const c_char,
    options: *const pa_options,
) -> i32 {
    install_panic_hook();
    let _ = take_panic_text();
    boundary(|| {
        let state = state_or!(state);
        let Some(path_text) = (unsafe { host::read_c_string(path, 4096) }) else {
            state.set_message("pa_exec_file：path 不是合法 C 字符串");
            return status::PA_ERR_INVALID;
        };
        let source = match read_source_via_fs(state, path_text.as_bytes()) {
            Ok(source) => source,
            Err(code) => return code,
        };
        // 复用唯一的编译／执行入口（`mode`/`opts` 的校验也由它负责，不在本函数复制第二份）。
        // SAFETY: state/path/mode/options 都是本函数按契约收到的指针；source 在调用期间存活。
        unsafe {
            pa_exec_string(
                state as *mut pa_state,
                source.as_ptr().cast(),
                source.len() as isize,
                path,
                mode,
                options,
            )
        }
    })
}

/// 经 `fs` 域读整个文件（`pa_exec_file` 用）；错误已写 `pa_errmsg`，直接返回状态码。
pub(crate) fn read_source_via_fs(state: &mut pa_state, path: &[u8]) -> Result<String, i32> {
    let instance = &state.instance;
    let handle = match instance.fs_open(path, 0, 0) {
        Ok(handle) => handle,
        Err(pyawa_core::CapabilityCallError::NotRegistered)
        | Err(pyawa_core::CapabilityCallError::NotImplemented) => {
            state.set_message(
                "pa_exec_file 未提供：该宿主没有注册 `fs` 域（最小 ABI 产物无能力提供者；电池版 `paL_newstate` 有）",
            );
            return Err(status::PA_ERR_NOTIMPLEMENTED);
        }
        Err(pyawa_core::CapabilityCallError::Machine(errno)) => {
            state.set_message(&format!("pa_exec_file：打开文件失败（errno {errno}）"));
            return Err(status::PA_ERR_RUNTIME);
        }
    };
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        match instance.fs_read(handle, &mut buffer) {
            Ok(0) => break,
            Ok(count) => bytes.extend_from_slice(&buffer[..count]),
            Err(pyawa_core::CapabilityCallError::Machine(errno)) => {
                let _ = instance.fs_close(handle);
                state.set_message(&format!("pa_exec_file：读取失败（errno {errno}）"));
                return Err(status::PA_ERR_RUNTIME);
            }
            Err(_) => {
                let _ = instance.fs_close(handle);
                state.set_message("pa_exec_file：`fs` 域未提供读取能力");
                return Err(status::PA_ERR_NOTIMPLEMENTED);
            }
        }
    }
    let _ = instance.fs_close(handle);
    String::from_utf8(bytes).map_err(|_| {
        state.set_message("pa_exec_file：文件不是合法 UTF-8（宿主用法错误）");
        status::PA_ERR_INVALID
    })
}


/// **CX-11-EXEMPT 白名单**：无 panic 面——只读 `len` 字节并拷进 `String`（长度上限由宿主给的 `len` 决定；
/// 不分配实例对象、不执行脚本；非法指针／非 UTF-8 一律回 `PA_ERR_INVALID` ✓）。
///
/// `pa_set_program_filename(st, name, len)`（round 176）：**设置 `co_filename` 的来源**
/// （CLI 在 `pa_exec_bytecode`／`pa_exec_string` 前调；不设 ⇒ 测试占位名 `<pyawa-test>` ✓）。
///
/// # Safety
///
/// `st` 必须是 `pa_create` 交回的存活状态；`name` 必须指向 `len` 个可读字节（NUL 不要求）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_set_program_filename(
    st: *mut pa_state,
    name: *const core::ffi::c_char,
    len: isize,
) -> i32 {
    let Some(state) = (unsafe { st.as_mut() }) else {
        return status::PA_ERR_INVALID;
    };
    if name.is_null() || len < 0 {
        return status::PA_ERR_INVALID;
    }
    let bytes = unsafe { core::slice::from_raw_parts(name.cast::<u8>(), len as usize) };
    match String::from_utf8(bytes.to_vec()) {
        Ok(text) => {
            state.program_filename = Some(text);
            status::PA_OK
        }
        Err(_) => status::PA_ERR_INVALID,
    }
}

/// `pa_set_memory_limit(st, limit)`：**每实例内存配额**（`AB-65`；`limit == 0` ⇒ 取消限制）。
///
/// 语义：活着的分配字节数（`OM-3` 的 `bytes_allocated`）超过 `limit` 时，分配器记一次命中，
/// 运行时在**下一条指令边界**抛**可捕获的** `MemoryError`（不 abort ✗）。宿主可在任意时刻调用
/// （改小到低于当前用量 ⇒ 下一次指令边界即抛 ✓）。配额区间按**活字节**算：对象释放后会回落，
/// 处理块／`finally` 仍可继续执行 ✓。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_set_memory_limit(state: *mut pa_state, limit: u64) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        state.instance.set_memory_limit(limit as usize);
        status::PA_OK
    })
}

/// `pa_memory_used(st, out)`：读取**当前**占用字节数（`OM-3` 的 `bytes_allocated`；`AB-66`）。
///
/// 宿主用它做指标／看门狗；`out` 必须可写（`NULL` ⇒ `PA_ERR_INVALID`）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针；`out` 要么 `NULL`、要么指向可写 `u64`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_memory_used(state: *mut pa_state, out: *mut u64) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if out.is_null() {
            return status::PA_ERR_INVALID;
        }
        // SAFETY: 调用方保证 out 可写。
        unsafe { *out = state.instance.bytes_allocated() as u64 };
        status::PA_OK
    })
}

/// `pa_exec_bytecode(st, buf, len)`：执行 `.pyac`——**产物容器与装载器尚未接线**（`P3-12`）⇒
/// **`.pyac` 装载器**（第 404 轮接线 ✓）：解码产物头部与代码段 ⇒ 执行（`IM-18`…`IM-21`、`BC-29`）。
///
/// `AB-60` 明写本条**没有 `mode` 参数**——模式／优化级／检查档位**三样都在产物头部** ✓
/// （`IM-19`），本函数**不**接受 `pa_options` ✓；头部那三项在**编译期**已经化进代码段 ✓。
///
/// **参数校验**（`AB-22`：已实现 ⇒ 与"未提供"必须区分 ✓）：
/// `buffer == NULL` 或 `length <= 0` ⇒ `PA_ERR_INVALID`；头部／代码段坏 ⇒ `PA_ERR_INVALID`；
/// **指令集版本不符 ⇒ `PA_ERR_INVALID`**（`BC-29`：判陈旧、不加载 ✓）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针；`buffer` 要么 `NULL`、要么指向 `length`
/// 字节可读。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_exec_bytecode(
    state: *mut pa_state,
    buffer: *const c_void,
    length: isize,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        state.exec_serial = state.exec_serial.wrapping_add(1);
        if buffer.is_null() || length <= 0 {
            state.set_message("字节码不合法：NULL 配非正长度（宿主用法错误）");
            return status::PA_ERR_INVALID;
        }
        // SAFETY: 调用方保证 buffer 指向 length 字节可读（本函数只读，不接管所有权）。
        let bytes = unsafe { core::slice::from_raw_parts(buffer.cast::<u8>(), length as usize) };
        let product = match pyawa_core::pyac::decode(
            bytes,
            pyawa_core::opcode_metadata::INSTRUCTION_SET_VERSION,
        ) {
            Ok(product) => product,
            Err(pyawa_core::pyac::PyacError::VersionMismatch { found, expected }) => {
                let message = format!("产物指令集版本 {found} 与运行时 {expected} 不符，判为陈旧（BC-29）");
                state.set_message(&message);
                return status::PA_ERR_INVALID;
            }
            Err(error) => {
                let message = format!("`.pyac` 产物读不出来：{error:?}");
                state.set_message(&message);
                return status::PA_ERR_INVALID;
            }
        };
        let unit = match pyawa_core::pyac::decode_unit(&product.code) {
            Ok(unit) => unit,
            Err(error) => {
                let message = format!("`.pyac` 代码段读不出来：{error:?}");
                state.set_message(&message);
                return status::PA_ERR_INVALID;
            }
        };
        let Some(frame_type) = state.instance.type_named("frame") else {
            state.set_message("引导期没有登记 frame 类型（内部缺陷）");
            return status::PA_ERR_RUNTIME;
        };
        ensure_module_name(state);
        // **`sys.modules["__main__"]`** ✓（task-20 第 2 轮）：CLI 走的是**这一条**（产物路径 ✓）。
        install_main_module(state);
        // **`co_filename` 的来源**（round 176）：CLI 在 `pa_exec_bytecode` 前用
        // `pa_set_program_filename` 给出**脚本路径** ✓（参照的 `f_code.co_filename` 就是它 ✓）。
        if std::env::var_os("PYAWA_FILENAME_DEBUG").is_some() {
            eprintln!("[filename] bytecode path program_filename={:?}", state.program_filename);
        }
        let code = match state.program_filename.as_deref() {
            Some(filename) => pyawa_core::compile::instantiate_named(&state.instance, &unit, filename),
            None => instantiate(&state.instance, &unit),
        };
        let namespace = state.globals;
        // 帧接手**一份新引用**（`Frame::for_code_with_namespace` 的口径）
        // SAFETY: namespace 由本状态持有，存活。
        unsafe { state.instance.incref_object(namespace.as_ptr()) };
        let frame = state
            .instance
            .alloc(Frame::for_code_with_namespace(frame_type, &code, namespace));
        let (code_status, message) = match pyawa_core::execute(&state.instance, &frame) {
            Ok(_) => (status::PA_OK, None),
            Err(ExecError::Raised { exception }) => {
                let message = Some(exception_message(&state.instance, exception.get()));
                // **归还异常引用**（round 81）：见 `pyawa_core::RaiseRef::discard`（RAII，阶段 2/A）✓。
                // **`SystemExit` 不能丢** ✗：宿主之后按它决定进程退出码／stderr 文本
                //（`uncaught_system_exit` 读 `pending_exception` ✓）。
                // SAFETY: exception 是存活对象；类型查表都在本实例内 ✓。
                let raised_type = unsafe { exception.get().as_ref() }.ty();
                let is_system_exit = state
                    .instance
                    .type_named("SystemExit")
                    .is_some_and(|base| state.instance.is_subtype(raised_type, base));
                if is_system_exit {
                    // **保留 `pending` 槽**（CLI 还要读它决定退出码），只归还 `Err` 那份。
                    exception.release_keeping_pending();
                } else {
                    // RAII：还 `Err` 那份；`pending` 槽若仍是它则清槽（同旧 `discard_raised`）。
                    exception.discard();
                }
                (status::PA_ERR_RUNTIME, message)
            }
            Err(ExecError::Interrupted) => (status::PA_ERR_INTERRUPT, None),
            Err(error) => (exec_error_status(&error), Some(exec_error_text(&error))),
        };
        drop(frame);
        drop(code);
        state.message = message.and_then(|text| CString::new(text.replace('\0', " ")).ok());
        code_status
    })
}

/// `pa_errmsg(pa_state *state)`：取错误信息（**借用**；`AB-48`：宿主禁止在后续 API 调用之后
/// 继续使用它）。没有错误信息时返回 `NULL`。
///
/// 本入口返回**指针**而不是状态码 ⇒ 走 [`boundary_ptr`]（panic 被捕获时给 `NULL`，
/// 说明写进实例消息；`AB-3`／`CX-11`）。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_errmsg(state: *mut pa_state) -> *const c_char {
    // 闭包**写在 `unsafe` 块外**：里面的 `unsafe` 块各自明确（不靠外层继承）。
    let read_message = || {
        let Some(state) = (unsafe { state.as_ref() }) else {
            return core::ptr::null();
        };
        match &state.message {
            Some(message) => message.as_ptr(),
            None => core::ptr::null(),
        }
    };
    // SAFETY: 调用方保证 state 是 pa_create 交回且尚未销毁的指针；boundary_ptr 只用它回填消息。
    unsafe { boundary_ptr(state, read_message) }
}

// ---- 版本三件套（§15.3 里唯一不依赖 `pa_create` 的三条）----

/// 版本字符串（静态、NUL 结尾，`§15` 的 `pa_version`）。
pub(crate) const VERSION_C: &[u8] = b"0.0.0\0";

/// `pa_version()`：Pyawa 版本字符串（静态）。
///
/// **CX-11-EXEMPT 白名单**：无 panic 面——返回静态常量的指针，不分配、不碰实例、不执行脚本。
///
/// # Safety
///
/// 返回的指针指向**静态**内存，进程存活期内一直有效；返回类型是 `*const c_char`。
#[unsafe(no_mangle)]
pub extern "C" fn pa_version() -> *const c_char {
    VERSION_C.as_ptr().cast::<c_char>()
}

/// `pa_abi_version()`：ABI 版本号（`AB-45` 的 `PA_ABI_VERSION`）。
///
/// **CX-11-EXEMPT 白名单**：无 panic 面——返回编译期常量的值，无函数体逻辑。
#[unsafe(no_mangle)]
pub extern "C" fn pa_abi_version() -> u32 {
    PA_ABI_VERSION
}

/// `pa_abi_size()`：函数表字节数（`AB-45` 的 `PA_ABI_SIZE`）。
///
/// **CX-11-EXEMPT 白名单**：无 panic 面——返回编译期常量的值，无函数体逻辑。
#[unsafe(no_mangle)]
pub extern "C" fn pa_abi_size() -> usize {
    PA_ABI_SIZE
}

/// `pa_gettop(st)`：当前栈深。
///
/// # Safety
///
/// `state` 必须是 `pa_create` 交回且尚未销毁的指针。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_gettop(state: *mut pa_state) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        state.stack.len() as i32
    })
}

/// `pa_settop(st, n)`：设置栈深（±；越界 `PA_ERR_INVALID`，`AB-12`）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_settop(state: *mut pa_state, count: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if count < 0 {
            return status::PA_ERR_INVALID;
        }
        let count = count as usize;
        if count < state.stack.len() {
            for slot in state.stack.truncate(count) {
                if slot.owned {
                    // SAFETY: 该引用由栈持有。
                    unsafe { state.instance.release_object(slot.object.as_ptr()) };
                }
            }
            return status::PA_OK;
        }
        let nil = state.instance.singletons().none();
        state.stack.grow_to(count, nil)
    })
}

/// `pa_pushvalue(st, idx)`：压入栈上某项的副本（持有一个引用，`AB-10`）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushvalue(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(slot) = state.stack.get(index) else {
            return status::PA_ERR_INVALID;
        };
        // SAFETY: 该槽位持有／借用一份存活引用。
        unsafe { state.instance.incref_object(slot.object.as_ptr()) };
        state.stack.push_owned(slot.object)
    })
}

/// `pa_pop(st, n)`：弹出并释放（`AB-10`／`OM-20`）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pop(state: *mut pa_state, count: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if count < 0 || count as usize > state.stack.len() {
            return status::PA_ERR_INVALID;
        }
        for _ in 0..count {
            if let Some(slot) = state.stack.pop_slot() {
                if slot.owned {
                    // SAFETY: 该引用由栈持有。
                    unsafe { state.instance.release_object(slot.object.as_ptr()) };
                }
            }
        }
        status::PA_OK
    })
}

/// `pa_type(st, idx)`：类型标签（取值见 [`stack::tag`]）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        match state.stack.get(index) {
            Some(slot) => tag_of(&state.instance, slot.object),
            None => status::PA_ERR_INVALID,
        }
    })
}

/// **`AB-76`**：真实类型身份（`pa_type` 仍只给 `AB-63` 的值类别）。
///
/// 对任意值返回其**真实类型对象**的不透明句柄（借用，`AB-15`；实例存活期内有效）：
/// 宿主对象 → 其注册类型、模块 → 模块类型、普通实例 → 其类、内建值 → 对应内建类型。
/// 越界／`typeid_out == NULL` ⇒ `PA_ERR_INVALID`。类型身份**不**用 `PA_THANDLE` 猜。
///
/// # Safety
///
/// `typeid_out` 必须可写；`state` 按 `AB-57`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_typeid(
    state: *mut pa_state,
    index: i32,
    typeid_out: *mut *mut c_void,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if typeid_out.is_null() {
            state.set_message("`AB-76`：`typeid_out` 为 NULL");
            return status::PA_ERR_INVALID;
        }
        let Some(slot) = state.stack.get(index) else {
            state.set_message("`AB-76`：栈索引越界");
            return status::PA_ERR_INVALID;
        };
        let ty = state.instance.type_of(slot.object);
        // 类型对象由注册表持有、实例存活期内有效 ⇒ 借用句柄可直接交回（AB-14／AB-15）。
        // SAFETY: 调用方保证 typeid_out 可写。
        unsafe { *typeid_out = ty.cast::<Header>().as_ptr().cast() };
        status::PA_OK
    })
}

/// 判定类函数（`pa_is*`）共用：命中给 1，否则 0；索引非法给 `PA_ERR_INVALID`。
///
/// **不含** `catch_unwind`——边界由下面 7 个导出入口各自显式加（`AB-3`／`CX-11`；
/// 于是机械化守卫在**每个入口的函数体**里都看得到 `boundary(`，不必靠"谁调了谁"的记忆）。
pub(crate) unsafe fn is_tag_inner(state: *mut pa_state, index: i32, wanted: i32) -> i32 {
    let state = state_or!(state);
    match state.stack.get(index) {
        Some(slot) => i32::from(tag_of(&state.instance, slot.object) == wanted),
        None => status::PA_ERR_INVALID,
    }
}

/// `pa_isnil(st, idx)`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_isnil(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { is_tag_inner(state, index, tag::PA_TNIL) })
}

/// `pa_isboolean(st, idx)`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_isboolean(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { is_tag_inner(state, index, tag::PA_TBOOLEAN) })
}

/// `pa_isinteger(st, idx)`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_isinteger(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { is_tag_inner(state, index, tag::PA_TINTEGER) })
}

/// `pa_isnumber(st, idx)`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_isnumber(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { is_tag_inner(state, index, tag::PA_TNUMBER) })
}

/// `pa_isstring(st, idx)`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_isstring(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { is_tag_inner(state, index, tag::PA_TSTRING) })
}

/// `pa_istable(st, idx)`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_istable(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { is_tag_inner(state, index, tag::PA_TTABLE) })
}

/// `pa_isfunction(st, idx)`。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_isfunction(state: *mut pa_state, index: i32) -> i32 {
    boundary(|| unsafe { is_tag_inner(state, index, tag::PA_TFUNCTION) })
}

/// `pa_pushnil(st)`：压入 `None`（+1）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushnil(state: *mut pa_state) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let nil = state.instance.singletons().none();
        // SAFETY: 单例由实例持有；栈要自己那份。
        unsafe { state.instance.incref_object(nil.as_ptr()) };
        state.stack.push_owned(nil)
    })
}

/// `pa_pushboolean(st, b)`：压入布尔（+1）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushboolean(state: *mut pa_state, value: i32) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let flag = state.instance.singletons().boolean(value != 0);
        // SAFETY: 单例由实例持有。
        unsafe { state.instance.incref_object(flag.as_ptr()) };
        state.stack.push_owned(flag)
    })
}

/// `pa_pushinteger(st, i)`：压入整数（+1）。
///
/// # Safety
///
/// 同 [`pa_gettop`]。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushinteger(state: *mut pa_state, value: i64) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let object = state.instance.new_int(value);
        state.stack.push_owned(object)
    })
}

