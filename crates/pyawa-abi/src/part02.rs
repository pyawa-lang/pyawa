// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
/// 简单标识符（模块名）：首字符字母或 `_`，其余字母／数字／`_`；`AB-67` 的树形名字**不允许点** ✗
/// （带点名的子树走 `pa_module_addsubmodule`）。
pub(crate) fn simple_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    if !(first.is_alphabetic() || first == '_') {
        return false;
    }
    characters.all(|character| character.is_alphanumeric() || character == '_')
}

/// 顶层模块名是否保留（静态名单 ＋ 本实例 `sys.modules` 已有名字）。
pub(crate) fn reserved_module_name(instance: &Instance, modules: NonNull<Header>, name: &str) -> bool {
    RESERVED_HOST_MODULE_NAMES.contains(&name) || instance.dict_get(modules, name).is_some()
}

/// 建一个**普通 Python 模块对象**：名字空间 dict ＋ `__name__` ＋ `AttributeObject`（`module` 类型）。
///
/// 返回 `(模块对象, 名字空间)`；模块对象的**初始引用**由调用方持有（随后交给 `sys.modules`／父模块／
/// 本实例的宿主模块表，具体见各 API）。
pub(crate) fn new_host_module(instance: &Instance, full_name: &str) -> (NonNull<Header>, NonNull<Header>) {
    let namespace = instance.new_dict();
    let name = instance.new_str(full_name);
    instance.dict_set(namespace, "__name__", name);
    let module_type = instance
        .type_named("module")
        .unwrap_or_else(|| instance.new_attribute_type("module"));
    let object = instance
        .alloc(AttributeObject::new(
            module_type,
            core::cell::RefCell::new(Some(namespace)),
        ))
        .into_raw()
        .cast::<Header>();
    (object, namespace)
}

/// 把模块句柄解析成记录（**只认本实例登记过的指针** ✓：不 deref 任意宿主指针，避免 UB）。
pub(crate) fn host_module_record<'a>(state: &'a pa_state, handle: *mut c_void) -> Option<&'a HostModule> {
    if handle.is_null() {
        return None;
    }
    state
        .host_modules
        .iter()
        .find(|module| core::ptr::addr_of!(***module) as *const HostModule as *mut c_void == handle)
        .map(|module| module.as_ref())
}

/// 取模块的名字空间（`mounted_instance_dict` 的同一份 dict；对象由记录持引用 ⇒ 存活 ✓）。
pub(crate) fn module_namespace(instance: &Instance, module: &HostModule) -> Option<NonNull<Header>> {
    pyawa_core::mounted_instance_dict(instance, module.object)
}

/// 模块注册类 API 的**统一前置检查**：诊断实例／回调期间／坏句柄 ⇒ 状态码。
pub(crate) fn module_edit_gate(state: &mut pa_state, handle: *mut c_void) -> Result<(), i32> {
    if state.diagnostic {
        return Err(status::PA_ERR_ABI);
    }
    if state.in_host_callback {
        state.set_message("`AB-67`：宿主函数回调内部禁止改模块结构（setup 阶段或两次调用之间才行）");
        return Err(status::PA_ERR_INVALID);
    }
    if host_module_record(state, handle).is_none() {
        state.set_message("`AB-67`：模块句柄无效（只认本实例 `pa_add_host_module`／`pa_module_addsubmodule` 交回的）");
        return Err(status::PA_ERR_INVALID);
    }
    Ok(())
}

/// **`AB-67`**：`pa_add_host_module(st, name, pa_module *out)` —— 建一个**顶层宿主模块**并登记进
/// 本实例的 `sys.modules`（`import <name>` 从第一行就能拿到 ✓）。名字不得是保留名／重复名，
/// 且必须是**简单标识符**（树形子模块走 `pa_module_addsubmodule`）。
///
/// # Safety
///
/// `state` 存活；`name` 是 NUL 结尾 UTF-8；`out` 可写（成功时写入不透明句柄，失败不动）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_add_host_module(
    state: *mut pa_state,
    name: *const c_char,
    out: *mut *mut c_void,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if state.diagnostic {
            return status::PA_ERR_ABI;
        }
        if state.in_host_callback {
            state.set_message("`AB-67`：宿主函数回调内部禁止改模块结构");
            return status::PA_ERR_INVALID;
        }
        if out.is_null() {
            return status::PA_ERR_INVALID;
        }
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        if !simple_identifier(&text) {
            state.set_message("`AB-67`：模块名必须是简单标识符（点分名走子模块 API）");
            return status::PA_ERR_INVALID;
        }
        let Some(modules) = state.instance.modules() else {
            return status::PA_ERR_RUNTIME;
        };
        if reserved_module_name(&state.instance, modules, &text) {
            state.set_message(&format!(
                "`AB-67`：模块名 `{text}` 是保留名或已存在（禁止覆盖内置模块）"
            ));
            return status::PA_ERR_INVALID;
        }
        let (object, namespace) = new_host_module(&state.instance, &text);
        // `sys.modules[<name>] = 模块对象`（`dict_set` 自己加一份引用 ✓）。
        state.instance.dict_set(modules, &text, object);
        // `namespace` 由模块对象持有（`mounted_instance_dict` 现取）⇒ 这里只锚住对象 ✓。
        let _ = namespace;
        state.host_modules.push(Box::new(HostModule {
            object,
            full_name: text,
        }));
        let handle = state
            .host_modules
            .last_mut()
            .expect("刚 push 过")
            .as_mut() as *mut HostModule as *mut c_void;
        // SAFETY: out 可写（上面检查过）。
        unsafe { *out = handle };
        status::PA_OK
    })
}

/// **`AB-78`**：模块注入函数的**统一投影**——"向模块对象写属性"（属性查找唯一，`AB-75`）。
///
/// 成功 ⇒ `PA_OK`；失败（模块对象拒写等）⇒ 归还异常引用并如实报错（`AB-22`）。
pub(crate) fn module_attribute_write(
    state: &mut pa_state,
    module_object: NonNull<Header>,
    name: &str,
    value: NonNull<Header>,
) -> i32 {
    match pyawa_core::attribute_write(&state.instance, module_object, name, value) {
        Ok(()) => status::PA_OK,
        Err(error) => {
            if let pyawa_core::ExecError::Raised { exception } = &error {
                // 宿主侧只取状态码＋消息：显式丢弃异常引用（RAII 幂等）。
                exception.discard();
            }
            state.set_message("`AB-78`：向模块对象写属性失败");
            status::PA_ERR_RUNTIME
        }
    }
}

/// **`AB-67`**：`pa_module_setconst(st, module, name)` —— 把**栈顶**的值装成模块常量（**消费**栈顶，
/// 语义同 `pa_setglobal`；值可以是裸数据或不透明句柄 ✓）。
///
/// # Safety
///
/// `state` 存活；`module` 是本实例交回的句柄；`name` 是 NUL 结尾 UTF-8。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_module_setconst(
    state: *mut pa_state,
    module: *mut c_void,
    name: *const c_char,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if let Err(code) = module_edit_gate(state, module) {
            return code;
        }
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        if !simple_identifier(&text) {
            return status::PA_ERR_INVALID;
        }
        let Some(slot) = state.stack.pop_slot() else {
            return status::PA_ERR_INVALID;
        };
        let module_object = host_module_record(state, module)
            .map(|module| module.object)
            .expect("gate 已确认句柄有效");
        let code = module_attribute_write(state, module_object, &text, slot.object);
        if slot.owned {
            // 栈交出一份引用；属性写自己又加了一份 ⇒ 把栈这份还掉 ✓（借用则不用动）。
            // SAFETY: slot.object 由本状态持有／借用，存活。
            unsafe { state.instance.release_object(slot.object.as_ptr()) };
        }
        code
    })
}

/// **`AB-67`**：`pa_module_addfunction(st, module, name, fn, const pa_sig *sig)` —— 把**宿主函数**
/// 装进模块（签名**必须同时给**，`AB-25`／`AB-51`；后续 `AB-69` 的 `pa_type_expr` 签名走另一 API）。
///
/// # Safety
///
/// 同 `pa_module_setconst`，另：`sig` 按 `AB-51` 契约可读。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_module_addfunction(
    state: *mut pa_state,
    module: *mut c_void,
    name: *const c_char,
    function: host::PaHostFn,
    sig: *const host::pa_sig,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if let Err(code) = module_edit_gate(state, module) {
            return code;
        }
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        if !simple_identifier(&text) {
            return status::PA_ERR_INVALID;
        }
        // AB-25：禁止无名签名的宿主函数。
        // SAFETY: 调用方按契约给出 sig。
        let Some(signature) = (unsafe { host::read_signature(sig) }) else {
            return status::PA_ERR_INVALID;
        };
        // **宿主模块的完整点分名**（task-6／缺口2：`__module__` 要报**所在模块**，
        // 子模块取 `parent.child` —— 与 `sys.modules` 的键同一口径）。
        let module_full_name = host_module_record(state, module)
            .map(|module| module.full_name.clone())
            .expect("gate 已确认句柄有效");
        let module_object = host_module_record(state, module)
            .map(|module| module.object)
            .expect("gate 已确认句柄有效");
        let namespace = host_module_record(state, module)
            .and_then(|module| module_namespace(&state.instance, module))
            .expect("gate 已确认句柄有效");
        // **`AB-52`／M4**：字符串 `type_expr` 求值（作用域＝宿主模块命名空间：
        // 名字先查模块自己的命名空间，再 builtins/类型注册表）。
        let (typed_params, typed_ret, has_declared_types) = match evaluate_pa_sig_types(
            state,
            &signature,
            Some(namespace),
        ) {
            Ok(evaluated) => evaluated,
            Err(message) => {
                state.set_message(&message);
                return status::PA_ERR_INVALID;
            }
        };
        // SAFETY: 调用方按契约给出 sig。
        let text_signature = unsafe { host::text_signature(&state.instance, sig) };
        let created = create_host_function(state, &text, function, &signature, text_signature);
        // **来源模块**（task-6／缺口2）：`pa_module_addfunction` 装的函数如实报宿主模块名。
        state
            .instance
            .set_builtin_function_module(created, &module_full_name);
        // **`AB-78`**：注入＝向模块对象写属性的投影（`created` 的初始引用由 `host_functions`
        // 账本持有；属性写自己加一份）。
        if module_attribute_write(state, module_object, &text, created) != status::PA_OK {
            return status::PA_ERR_RUNTIME;
        }
        if has_declared_types {
            register_pa_sig_typed_signature(
                state,
                function,
                typed_params,
                typed_ret,
                signature.flags,
            );
        }
        status::PA_OK
    })
}

/// **`AB-79`**：把模块句柄对应的**模块对象**压栈（栈契约 **+1**；§12.13 #4）。
///
/// 使 C 宿主可对模块对象调用 `pa_set_object_ops`／`pa_setfield` 等普通对象 API（`AB-75` 模块态）。
/// `module` 必须是本实例 `pa_add_host_module`／`pa_module_addsubmodule` 交回的句柄，否则
/// `PA_ERR_INVALID`（`AB-22`）；同一句柄可多次上栈。
///
/// # Safety
///
/// `state`／`module` 按 `AB-67` 契约；`state` 存活。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_pushmodule(state: *mut pa_state, module: *mut c_void) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        let Some(record) = host_module_record(state, module) else {
            state.set_message("`AB-79`：模块句柄无效（只认本实例交回的模块）");
            return status::PA_ERR_INVALID;
        };
        let object = record.object;
        // 模块对象由模块记录持有；栈要自己那份。
        // SAFETY: object 由 host_modules 账本持有，实例存活期内有效。
        unsafe { state.instance.incref_object(object.as_ptr()) };
        state.stack.push_owned(object)
    })
}

/// **`AB-67`**：`pa_module_addsubmodule(st, parent, name, pa_module *out)` —— 在已有宿主模块下建
/// **子模块**（树形命名空间）：登记 `sys.modules["<parent>.<name>"]`、挂到父模块属性上 ✓。
/// `import myapp.api`／`from myapp.api import f` 都靠这两步 ✓。
///
/// # Safety
///
/// 同 `pa_add_host_module`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_module_addsubmodule(
    state: *mut pa_state,
    parent: *mut c_void,
    name: *const c_char,
    out: *mut *mut c_void,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if let Err(code) = module_edit_gate(state, parent) {
            return code;
        }
        if out.is_null() {
            return status::PA_ERR_INVALID;
        }
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            return status::PA_ERR_INVALID;
        };
        if !simple_identifier(&text) {
            return status::PA_ERR_INVALID;
        }
        let (parent_object, parent_name) = host_module_record(state, parent)
            .map(|module| (module.object, module.full_name.clone()))
            .expect("gate 已确认句柄有效");
        let full_name = format!("{parent_name}.{text}");
        let Some(modules) = state.instance.modules() else {
            return status::PA_ERR_RUNTIME;
        };
        if state.instance.dict_get(modules, &full_name).is_some() {
            state.set_message(&format!("`AB-67`：模块 `{full_name}` 已存在（禁止覆盖）"));
            return status::PA_ERR_INVALID;
        }
        let (object, namespace) = new_host_module(&state.instance, &full_name);
        // ① `sys.modules[<full>] = 子模块`；② 父模块属性 `<name> = 子模块`
        // （`AB-78`：② 是"向模块对象写属性"的统一投影）。
        state.instance.dict_set(modules, &full_name, object);
        if module_attribute_write(state, parent_object, &text, object) != status::PA_OK {
            return status::PA_ERR_RUNTIME;
        }
        let _ = namespace;
        state.host_modules.push(Box::new(HostModule {
            object,
            full_name,
        }));
        let handle = state
            .host_modules
            .last_mut()
            .expect("刚 push 过")
            .as_mut() as *mut HostModule as *mut c_void;
        // SAFETY: out 可写（上面检查过）。
        unsafe { *out = handle };
        status::PA_OK
    })
}

// ---- `AB-69`：宿主函数签名（`pa_type_expr` 句柄版）-----------------------------------------------

/// `pa_type_expr` 的**指针版边界**（`catch_unwind`；panic ⇒ `NULL` ＋ 实例消息，`AB-26` 同一口径）。
pub(crate) fn boundary_ty<F>(state: *mut pa_state, body: F) -> *mut c_void
where
    F: FnOnce() -> *mut c_void,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(pointer) => pointer,
        Err(_) => {
            // SAFETY: state 由调用方按契约给出；`NULL` 时只返回 NULL。
            if let Some(state) = unsafe { state.as_mut() } {
                state.set_message("`pa_type_expr` 构造期间发生内部 panic（AB-26 边界已接住）");
            }
            core::ptr::null_mut()
        }
    }
}

/// 解析一个 `pa_type_expr` 句柄（**只认本实例建过的** ✓：不 deref 任意宿主指针）。
pub(crate) fn ty_handle<'a>(state: &'a pa_state, handle: *mut c_void) -> Option<&'a host_signature::TyExpr> {
    if handle.is_null() {
        return None;
    }
    state
        .host_tys
        .iter()
        .find(|ty| core::ptr::addr_of!(***ty) as *const host_signature::TyExpr as *mut c_void == handle)
        .map(|ty| ty.as_ref())
}

/// 把一个类型表达式登记进实例并交出不透明句柄。
pub(crate) fn push_ty(state: &mut pa_state, expression: host_signature::TyExpr) -> *mut c_void {
    state.host_tys.push(Box::new(expression));
    state
        .host_tys
        .last_mut()
        .expect("刚 push 过")
        .as_mut() as *mut host_signature::TyExpr as *mut c_void
}

/// `pa_type_expr` 构造的统一前置（诊断实例 ⇒ `NULL`）。返回 `true` 表示可以继续。
pub(crate) fn ty_gate(state: &pa_state) -> bool {
    !state.diagnostic
}

/// 具名类型解析：先查**运行时类型注册表**（内建名，如 `int`／`list`），再查**模块全局**（宿主类型
/// 由 `pa_newtype` 注册时同时进了全局 ✓）。**解析时机＝声明签名时** ⇒ 宿主必须先注册类型再声明签名 ✓。
pub(crate) fn resolve_named_type(state: &pa_state, name: &str) -> Option<NonNull<pyawa_core::TypeObject>> {
    if let Some(ty) = state.instance.type_named(name) {
        return Some(ty);
    }
    let value = state.instance.dict_get(state.globals, name)?;
    state.instance.as_type(value)
}

/// `pa_type_expr pa_type_expr_runtime_tag(pa_state *state, int tag)`：`AB-63` 的运行时标签。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_runtime_tag(state: *mut pa_state, tag: i32) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        if !(stack::tag::PA_TNIL..=stack::tag::PA_TBYTES).contains(&tag) {
            state.set_message("`pa_type_expr_runtime_tag`：tag 不在 `AB-63` 的取值域（0..=8）");
            return core::ptr::null_mut();
        }
        push_ty(state, host_signature::TyExpr::RuntimeTag(tag))
    })
}

/// `pa_type_expr pa_type_expr_named(pa_state *state, const char *name)`：具名类型（**同一性＝类型对象**）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_named(
    state: *mut pa_state,
    name: *const c_char,
) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            state.set_message("`pa_type_expr_named`：name 不是合法 UTF-8 C 串");
            return core::ptr::null_mut();
        };
        let Some(ty) = resolve_named_type(state, &text) else {
            state.set_message(&format!(
                "`pa_type_expr_named`：找不到类型 `{text}`（内置类型可由运行时解析；宿主类型须先 `pa_newtype`）"
            ));
            return core::ptr::null_mut();
        };
        push_ty(state, host_signature::TyExpr::Named(ty))
    })
}

/// 读一个 `pa_type_expr` 句柄并 **clone** 出来（构造复合类型时用；句柄仍归实例所有 ✓）。
pub(crate) fn clone_ty(state: &pa_state, handle: *mut c_void, what: &str) -> Option<host_signature::TyExpr> {
    let Some(expression) = ty_handle(state, handle) else {
        return None;
    };
    let _ = what;
    Some(expression.clone())
}

/// `pa_type_expr pa_type_expr_list_of(pa_state *state, pa_type_expr elem)`：`list[T]`（边界只核 list 身份，`TS-35`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_list_of(state: *mut pa_state, elem: *mut c_void) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        let Some(elem) = clone_ty(state, elem, "elem") else {
            state.set_message("`pa_type_expr_list_of`：elem 句柄无效");
            return core::ptr::null_mut();
        };
        push_ty(state, host_signature::TyExpr::ListOf(Box::new(elem)))
    })
}

/// `pa_type_expr pa_type_expr_dict_of(pa_state *state, pa_type_expr k, pa_type_expr v)`：`dict[K, V]`（只核 dict 身份）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_dict_of(
    state: *mut pa_state,
    key: *mut c_void,
    value: *mut c_void,
) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        let Some(key) = clone_ty(state, key, "k") else {
            state.set_message("`pa_type_expr_dict_of`：k 句柄无效");
            return core::ptr::null_mut();
        };
        let Some(value) = clone_ty(state, value, "v") else {
            state.set_message("`pa_type_expr_dict_of`：v 句柄无效");
            return core::ptr::null_mut();
        };
        push_ty(
            state,
            host_signature::TyExpr::DictOf(Box::new(key), Box::new(value)),
        )
    })
}

/// `pa_type_expr pa_type_expr_optional(pa_state *state, pa_type_expr t)`：`T?`（`None` 或 `T`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_optional(state: *mut pa_state, inner: *mut c_void) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        let Some(inner) = clone_ty(state, inner, "t") else {
            state.set_message("`pa_type_expr_optional`：t 句柄无效");
            return core::ptr::null_mut();
        };
        push_ty(state, host_signature::TyExpr::Optional(Box::new(inner)))
    })
}

/// 从 `const pa_type_expr *` 读一段句柄（`n == 0` ⇒ 空；`NULL` 配 `n > 0` ⇒ `None`）。
pub(crate) unsafe fn read_ty_array(
    state: &pa_state,
    handles: *const *mut c_void,
    count: usize,
) -> Option<Vec<host_signature::TyExpr>> {
    if count == 0 {
        return Some(Vec::new());
    }
    if handles.is_null() {
        return None;
    }
    let mut expressions = Vec::with_capacity(count);
    for index in 0..count {
        // SAFETY: 调用方保证数组可读 count 个指针。
        let handle = unsafe { *handles.add(index) };
        expressions.push(clone_ty(state, handle, "元素")?);
    }
    Some(expressions)
}

/// `pa_type_expr pa_type_expr_union(pa_state *state, const pa_type_expr *ts, size_t n)`：`T | U | …`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_union(
    state: *mut pa_state,
    members: *const *mut c_void,
    count: usize,
) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        // SAFETY: 调用方按 `n` 给出数组。
        let Some(members) = (unsafe { read_ty_array(state, members, count) }) else {
            state.set_message("`pa_type_expr_union`：成员句柄无效（或 NULL 配 n>0）");
            return core::ptr::null_mut();
        };
        if members.is_empty() {
            state.set_message("`pa_type_expr_union`：至少要有 1 个成员");
            return core::ptr::null_mut();
        }
        push_ty(state, host_signature::TyExpr::Union(members))
    })
}

/// `pa_type_expr pa_type_expr_callable(pa_state *state, const pa_type_expr *params, size_t n, pa_type_expr ret)`：`Callable[[…], R]`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_callable(
    state: *mut pa_state,
    params: *const *mut c_void,
    count: usize,
    ret: *mut c_void,
) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        // SAFETY: 调用方按 `n` 给出数组。
        let Some(params) = (unsafe { read_ty_array(state, params, count) }) else {
            state.set_message("`pa_type_expr_callable`：形参句柄无效");
            return core::ptr::null_mut();
        };
        let Some(ret) = clone_ty(state, ret, "ret") else {
            state.set_message("`pa_type_expr_callable`：返回类型句柄无效");
            return core::ptr::null_mut();
        };
        push_ty(
            state,
            host_signature::TyExpr::Callable {
                params,
                ret: Box::new(ret),
            },
        )
    })
}

/// `pa_type_expr pa_type_expr_var(pa_state *state, const char *name)`：类型变量 `T`（配 `tparams`）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_var(state: *mut pa_state, name: *const c_char) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        // SAFETY: 调用方保证 name 是 NUL 结尾。
        let Some(text) = (unsafe { host::read_c_string(name, 4096) }) else {
            state.set_message("`pa_type_expr_var`：name 不是合法 UTF-8 C 串");
            return core::ptr::null_mut();
        };
        if !simple_identifier(&text) {
            state.set_message("`pa_type_expr_var`：类型变量名必须是简单标识符");
            return core::ptr::null_mut();
        }
        push_ty(state, host_signature::TyExpr::Var(text))
    })
}

/// `pa_type_expr pa_type_expr_apply(pa_state *state, pa_type_expr base, const pa_type_expr *args, size_t n)`：宿主泛型
/// `Base[Args…]`；**边界只核基底**（擦除类型身份，`TS-35` ✓）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_type_expr_apply(
    state: *mut pa_state,
    base: *mut c_void,
    args: *const *mut c_void,
    count: usize,
) -> *mut c_void {
    boundary_ty(state, || {
        let Some(state) = (unsafe { state.as_mut() }) else {
            return core::ptr::null_mut();
        };
        if !ty_gate(state) {
            return core::ptr::null_mut();
        }
        let Some(base) = clone_ty(state, base, "base") else {
            state.set_message("`pa_type_expr_apply`：base 句柄无效");
            return core::ptr::null_mut();
        };
        // SAFETY: 调用方按 `n` 给出数组。
        let Some(args) = (unsafe { read_ty_array(state, args, count) }) else {
            state.set_message("`pa_type_expr_apply`：类型实参句柄无效");
            return core::ptr::null_mut();
        };
        push_ty(state, host_signature::TyExpr::Apply(Box::new(base), args))
    })
}

/// `int pa_func_set_signature(pa_state *state, pa_host_fn function, const pa_type_expr *params, size_t nparams,
/// pa_type_expr ret, const pa_type_expr *tparams, size_t ntparams, unsigned flags)`：**给已注册的宿主函数声明签名**。
///
/// 口径（`SPEC-c-abi` `AB-69`）：
/// * 形状 v1：**带 `state` 参数**（签名按实例存 ✓；用户草案里的无 `state` 版无法满足 `AB-64`）；
///   返回 `int` 状态码（`AB-19`），构造失败经 `pa_errmsg` 说明；
/// * **与函数同一时刻给**：必须在该函数**注册之后、任何执行之前**（注册时记下执行序号；声明时
///   序号必须未变）⇒ 晚声明 ⇒ `PA_ERR_INVALID`；
/// * `params` 与注册时的 `pa_sig.nparams` **一一对应**（类型只在 `pa_type_expr` 里；可选／变参的
///   **个数**语义仍由 `pa_sig` 的 `flags` 表达 ✓）；`flags` v1 保留（必须 0）；
/// * 不声明 ＝ 未标注 ⇒ 不检查（与今天一致 ✓）。
///
/// # Safety
///
/// `state` 存活；`function` 是本实例注册过的 C 函数；`params`／`tparams` 按 `n` 给出句柄数组；
/// 所有句柄都必须是本实例建过的 `pa_type_expr`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pa_func_set_signature(
    state: *mut pa_state,
    function: host::PaHostFn,
    params: *const *mut c_void,
    nparams: usize,
    ret: *mut c_void,
    tparams: *const *mut c_void,
    ntparams: usize,
    flags: u32,
) -> i32 {
    boundary(|| {
        let state = state_or!(state);
        if state.diagnostic {
            return status::PA_ERR_ABI;
        }
        if state.in_host_callback {
            state.set_message("`AB-69`：宿主函数回调内部不能声明签名（setup／调用之间才行）");
            return status::PA_ERR_INVALID;
        }
        if flags != 0 {
            state.set_message("`AB-69`：`flags` v1 保留，必须为 0");
            return status::PA_ERR_INVALID;
        }
        // 已注册过？同时取注册时的形参个数／名字（用于一一对应校验）。
        let mut found: Option<(String, usize)> = None;
        for header in &state.host_functions {
            // SAFETY: host_functions 只存本实例的宿主函数对象。
            let host = unsafe { &*header.as_ptr().cast::<host::HostFunction>() };
            if same_host_function(host.function_pointer(), function) {
                found = Some((host.host_name().to_owned(), host.arity()));
                break;
            }
        }
        let Some((name, arity)) = found else {
            state.set_message("`AB-69`：该 C 函数没有在本实例注册过（先 `pa_register`／`pa_module_addfunction`）");
            return status::PA_ERR_INVALID;
        };
        // "同一时刻给"：注册时的执行序号必须仍是当前序号（注册后还没跑过脚本）。
        let mut seen = false;
        for (registered, serial) in &state.host_function_serials {
            if same_host_function(*registered, function) {
                seen = true;
                if *serial != state.exec_serial {
                    state.set_message(&format!(
                        "`AB-69`：宿主函数 `{name}` 的签名必须在注册后、任何执行之前声明（已错过窗口）"
                    ));
                    return status::PA_ERR_INVALID;
                }
            }
        }
        if !seen {
            state.set_message("`AB-69`：宿主函数注册序号缺失（内部不一致）");
            return status::PA_ERR_RUNTIME;
        }
        if nparams != arity {
            state.set_message(&format!(
                "`AB-69`：`nparams`={nparams} 与注册时 `pa_sig.nparams`={arity} 不一致（类型只在 pa_type_expr 里）"
            ));
            return status::PA_ERR_INVALID;
        }
        // SAFETY: 调用方按 `nparams` 给出数组。
        let Some(params) = (unsafe { read_ty_array(state, params, nparams) }) else {
            state.set_message("`AB-69`：形参类型句柄无效");
            return status::PA_ERR_INVALID;
        };
        let ret = if ret.is_null() {
            None
        } else {
            let Some(ret) = clone_ty(state, ret, "ret") else {
                state.set_message("`AB-69`：返回类型句柄无效");
                return status::PA_ERR_INVALID;
            };
            Some(ret)
        };
        // SAFETY: 调用方按 `ntparams` 给出数组。
        let Some(tparams) = (unsafe { read_ty_array(state, tparams, ntparams) }) else {
            state.set_message("`AB-69`：类型变量句柄无效");
            return status::PA_ERR_INVALID;
        };
        let mut variable_names = Vec::with_capacity(tparams.len());
        for expression in &tparams {
            let host_signature::TyExpr::Var(name) = expression else {
                state.set_message("`AB-69`：`tparams` 里的句柄必须是 `pa_type_expr_var` 建的");
                return status::PA_ERR_INVALID;
            };
            variable_names.push(name.clone());
        }
        // 同一 C 函数至多一条签名；重复声明（仍在窗口内）⇒ 覆盖（宿主可改主意，窗口规则仍守 ✓）。
        state
            .host_typed_signatures
            .retain(|signature| !same_host_function(signature.function, function));
        state
            .host_typed_signatures
            .push(host_signature::TypedSignature {
                function,
                params,
                ret,
                tparams: variable_names,
                flags,
            });
        status::PA_OK
    })
}

