// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
use cranelift::codegen::ir::UserFuncName;
use cranelift::prelude::*;
use cranelift_frontend::FunctionBuilderContext;
use cranelift_jit::JITModule;
use cranelift_module::{FuncId, Linkage, Module};

use crate::analysis::analyze;
use crate::predicate::{BlockReason, Plan};

use super::emit::build_function;
/// 编译一份 [`Plan`]：成功返回函数号与机器码字节数。
///
/// `token` 只用来给函数起唯一名字（同一 `code object` 只编译一次）。
pub fn compile(
    module: &mut JITModule,
    plan: &Plan,
    token: u32,
    intrinsics: &std::collections::HashMap<usize, u8>,
) -> Result<(FuncId, usize), BlockReason> {
    let target = module.target_config();
    let pointer = target.pointer_type();

    let mut signature = module.make_signature();
    signature.params.push(AbiParam::new(pointer)); // locals（载荷数组）
    signature.params.push(AbiParam::new(pointer)); // kinds（种类字数组）
    signature.params.push(AbiParam::new(pointer)); // out（返回值载荷）
    signature.params.push(AbiParam::new(pointer)); // globals（预解析的 i64 全局值数组）
    signature.params.push(AbiParam::new(pointer)); // code（`CodeObject` 指针，供属性 helper 取名字）
    signature.params.push(AbiParam::new(pointer)); // 回调上下文（不透明的 Instance 指针）
    signature.params.push(AbiParam::new(pointer)); // 回调函数指针
    signature.returns.push(AbiParam::new(types::I64));

    let name = format!("pyawa_jit_{token}");
    let func = module
        .declare_function(&name, Linkage::Local, &signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    // `LOAD_ATTR` 的唯一 helper（只查实例字典、只接精确 int；不跑用户代码）。
    let mut attr_signature = module.make_signature();
    attr_signature.params.push(AbiParam::new(pointer)); // Instance
    attr_signature.params.push(AbiParam::new(pointer)); // CodeObject
    attr_signature.params.push(AbiParam::new(types::I64)); // object
    attr_signature.params.push(AbiParam::new(types::I64)); // name index
    attr_signature.params.push(AbiParam::new(pointer)); // payload out
    attr_signature.returns.push(AbiParam::new(types::I64));
    let attr_func_id = module
        .declare_function("pyawa_jit_load_attr", Linkage::Import, &attr_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let mut store_signature = module.make_signature();
    store_signature.params.push(AbiParam::new(pointer)); // Instance
    store_signature.params.push(AbiParam::new(pointer)); // CodeObject
    store_signature.params.push(AbiParam::new(types::I64)); // object
    store_signature.params.push(AbiParam::new(types::I64)); // name index
    store_signature.params.push(AbiParam::new(types::I64)); // payload
    store_signature.returns.push(AbiParam::new(types::I64));
    let store_func_id = module
        .declare_function("pyawa_jit_store_attr", Linkage::Import, &store_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let mut call_signature = module.make_signature();
    call_signature.params.push(AbiParam::new(pointer)); // Instance
    call_signature.params.push(AbiParam::new(pointer)); // CodeObject
    call_signature.params.push(AbiParam::new(types::I64)); // callable payload
    call_signature.params.push(AbiParam::new(types::I64)); // callable kind
    call_signature.params.push(AbiParam::new(pointer)); // args payload
    call_signature.params.push(AbiParam::new(pointer)); // args kinds
    call_signature.params.push(AbiParam::new(types::I64)); // nargs
    call_signature.params.push(AbiParam::new(pointer)); // out
    call_signature.returns.push(AbiParam::new(types::I64));
    let call_func_id = module
        .declare_function("pyawa_jit_call_tail", Linkage::Import, &call_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;
    let call_value_func_id = module
        .declare_function("pyawa_jit_call_value", Linkage::Import, &call_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;
    let mut return_signature = module.make_signature();
    return_signature.params.push(AbiParam::new(pointer)); // Instance
    return_signature.params.push(AbiParam::new(types::I64)); // object payload
    return_signature.returns.push(AbiParam::new(types::I64));
    let return_object_func_id = module
        .declare_function("pyawa_jit_return_object", Linkage::Import, &return_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let mut method_signature = module.make_signature();
    method_signature.params.push(AbiParam::new(pointer)); // Instance
    method_signature.params.push(AbiParam::new(pointer)); // CodeObject
    method_signature.params.push(AbiParam::new(types::I64)); // object payload
    method_signature.params.push(AbiParam::new(types::I64)); // object kind
    method_signature.params.push(AbiParam::new(types::I64)); // name index
    method_signature.params.push(AbiParam::new(pointer)); // args payload
    method_signature.params.push(AbiParam::new(pointer)); // args kinds
    method_signature.params.push(AbiParam::new(types::I64)); // nargs
    method_signature.params.push(AbiParam::new(pointer)); // out
    method_signature.returns.push(AbiParam::new(types::I64));
    let method_func_id = module
        .declare_function("pyawa_jit_call_method", Linkage::Import, &method_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let mut method_len_signature = module.make_signature();
    method_len_signature.params.push(AbiParam::new(pointer));
    method_len_signature.params.push(AbiParam::new(pointer));
    method_len_signature.params.push(AbiParam::new(types::I64));
    method_len_signature.params.push(AbiParam::new(types::I64));
    method_len_signature.params.push(AbiParam::new(types::I64));
    method_len_signature.params.push(AbiParam::new(pointer));
    method_len_signature.returns.push(AbiParam::new(types::I64));
    let method_len_func_id = module
        .declare_function("pyawa_jit_call_method_len", Linkage::Import, &method_len_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let mut subscr_signature = module.make_signature();
    subscr_signature.params.push(AbiParam::new(pointer)); // Instance
    subscr_signature.params.push(AbiParam::new(types::I64)); // object
    subscr_signature.params.push(AbiParam::new(types::I64)); // key payload
    subscr_signature.params.push(AbiParam::new(types::I64)); // key kind
    subscr_signature.params.push(AbiParam::new(pointer)); // payload out
    subscr_signature.returns.push(AbiParam::new(types::I64));
    let subscr_func_id = module
        .declare_function("pyawa_jit_subscr", Linkage::Import, &subscr_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;
    let mut iter_signature = module.make_signature();
    iter_signature.params.push(AbiParam::new(pointer)); // Instance
    iter_signature.params.push(AbiParam::new(types::I64)); // object
    iter_signature.params.push(AbiParam::new(types::I64)); // index
    iter_signature.params.push(AbiParam::new(types::I64)); // index kind
    iter_signature.params.push(AbiParam::new(pointer)); // out
    iter_signature.returns.push(AbiParam::new(types::I64));
    let iter_func_id = module
        .declare_function("pyawa_jit_iter", Linkage::Import, &iter_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let mut store_subscr_signature = module.make_signature();
    store_subscr_signature.params.push(AbiParam::new(pointer)); // Instance
    store_subscr_signature.params.push(AbiParam::new(types::I64)); // container
    store_subscr_signature.params.push(AbiParam::new(types::I64)); // key payload
    store_subscr_signature.params.push(AbiParam::new(types::I64)); // key kind
    store_subscr_signature.params.push(AbiParam::new(types::I64)); // payload
    store_subscr_signature.returns.push(AbiParam::new(types::I64));
    let store_subscr_func_id = module
        .declare_function("pyawa_jit_store_subscr", Linkage::Import, &store_subscr_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let mut intrinsic_signature = module.make_signature();
    intrinsic_signature.params.push(AbiParam::new(pointer)); // Instance
    intrinsic_signature.params.push(AbiParam::new(types::I64)); // intrinsic id
    intrinsic_signature.params.push(AbiParam::new(types::I64)); // a payload
    intrinsic_signature.params.push(AbiParam::new(types::I64)); // a kind
    intrinsic_signature.params.push(AbiParam::new(types::I64)); // b payload
    intrinsic_signature.params.push(AbiParam::new(types::I64)); // b kind
    intrinsic_signature.params.push(AbiParam::new(types::I64)); // c payload
    intrinsic_signature.params.push(AbiParam::new(types::I64)); // c kind
    intrinsic_signature.params.push(AbiParam::new(pointer)); // out
    intrinsic_signature.returns.push(AbiParam::new(types::I64));
    let intrinsic_func_id = module
        .declare_function("pyawa_jit_intrinsic", Linkage::Import, &intrinsic_signature)
        .map_err(|_| BlockReason::UnsupportedTarget)?;

    let analysis = analyze(plan)?;

    let mut context = module.make_context();
    context.func.signature = signature;
    context.func.name = UserFuncName::user(0, func.as_u32());
    let mut builder_context = FunctionBuilderContext::new();
    let attr_func = module.declare_func_in_func(attr_func_id, &mut context.func);
    let store_func = module.declare_func_in_func(store_func_id, &mut context.func);
    let call_func = module.declare_func_in_func(call_func_id, &mut context.func);
    let call_value_func = module.declare_func_in_func(call_value_func_id, &mut context.func);
    let return_object_func = module.declare_func_in_func(return_object_func_id, &mut context.func);
    let method_func = module.declare_func_in_func(method_func_id, &mut context.func);
    let method_len_func = module.declare_func_in_func(method_len_func_id, &mut context.func);
    let subscr_func = module.declare_func_in_func(subscr_func_id, &mut context.func);
    let iter_func = module.declare_func_in_func(iter_func_id, &mut context.func);
    let store_subscr_func = module.declare_func_in_func(store_subscr_func_id, &mut context.func);
    let intrinsic_func = module.declare_func_in_func(intrinsic_func_id, &mut context.func);
    build_function(
        &mut context.func,
        &mut builder_context,
        target,
        plan,
        &analysis,
        attr_func,
        store_func,
        call_func,
        call_value_func,
        return_object_func,
        method_func,
        method_len_func,
        subscr_func,
        iter_func,
        store_subscr_func,
        intrinsic_func,
        intrinsics,
    )?;

    module.define_function(func, &mut context).map_err(|_| BlockReason::UnsupportedTarget)?;
    let size = context.compiled_code().map(|code| code.code_buffer().len()).unwrap_or(0);
    module.clear_context(&mut context);
    module.finalize_definitions().map_err(|_| BlockReason::UnsupportedTarget)?;
    Ok((func, size))
}

