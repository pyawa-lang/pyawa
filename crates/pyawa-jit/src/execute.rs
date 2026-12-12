//! 进帧准备、调机器码、把结果搬回 [`Value`]（`DESIGN-JIT` §7 的 ABI 那一节）。

use pyawa_core::{CodeObject, Frame, Instance, Value};

use crate::cache::MachineCode;
use crate::codegen::{TAG_BOOL, TAG_INT};
use crate::result::small_or_object;

/// 生成代码的入口签名（`DESIGN-JIT` §7）。
///
/// `locals`／`kinds` 是**影子数组**（见 `codegen`），`out` 是返回值载荷；`context` 是给中断
/// 回调用的**不透明**指针，`interrupt` 是回调本身。返回标签：`0` 回落／`1` int／`2` bool。
type CompiledFn =
    unsafe extern "C" fn(*mut i64, *mut i64, *mut i64, *const i64, *const (), *const ()) -> u64;

/// 种类字：精确 `int`（与 `codegen` 同口径）。
const KIND_INT: i64 = 0;
/// 种类字：**未绑定**（进场时所有非参数槽都从这里开始）。
const KIND_UNBOUND: i64 = 2;

/// 回边中断回调 —— 生成代码唯一的 Rust 回调，**只**问 `Instance::interrupted()`。
///
/// # Safety
///
/// `context` 必须是 [`run`] 里那个存活着的 `Instance` 指针。
unsafe extern "C" fn interrupt_probe(context: *const ()) -> i64 {
    // SAFETY: `run` 传的是它自己存活的 `&Instance`（见下面的调用点）。
    let instance = unsafe { &*context.cast::<Instance>() };
    i64::from(instance.interrupted())
}

/// 试着让机器码跑完整帧。
///
/// 返回 `None` ＝ 这一帧交给解释器从 `ip = 0` 重跑（**帧未被改动**）；`Some(value)` ＝ 结果是
/// 一份**新引用**（与解释器 `RETURN_VALUE` 同口径，由调用方接手）。
pub fn run<'a>(instance: &'a Instance, code: &CodeObject, frame: &Frame, machine: MachineCode) -> Option<Value<'a>> {
    let nlocals = frame.local_count();
    if nlocals != machine.nlocals {
        return None;
    }
    // 影子数组：载荷与种类字各一份。参数槽必须是**精确 int**（`bool`／int 子类／其余 ⇒ 回落）。
    let mut locals = vec![0i64; nlocals];
    let mut kinds = vec![KIND_UNBOUND; nlocals];
    for (slot, kind) in kinds.iter_mut().enumerate() {
        match frame.local(slot) {
            Ok(Some(raw)) => {
                if instance.type_of(raw) != instance.singletons().int_type() {
                    return None;
                }
                locals[slot] = instance.int_value(raw)?;
                *kind = KIND_INT;
            }
            // 未绑定：种类字保持 2，生成代码读到它就回落（让解释器抛 `UnboundLocalError`）。
            Ok(None) => {}
            Err(_) => return None,
        }
    }

    // 全局值在**进帧前**解析成 i64 数组；帧内没有 CALL，所以执行期间不会变。
    // 任一全局缺失／不是精确 int（例如 `len` 这类内建）⇒ 整帧回落。
    let mut globals = Vec::with_capacity(machine.globals.len());
    if !machine.globals.is_empty() {
        let mapping = frame.effective_globals()?;
        for &name_index in &machine.globals {
            let name = code.name_at(name_index)?;
            let object = instance.dict_get(mapping, name)?;
            if instance.type_of(object) != instance.singletons().int_type() {
                return None;
            }
            globals.push(instance.int_value(object)?);
        }
    }

    let mut out = 0i64;
    let context = (instance as *const Instance).cast::<()>();
    let interrupt = interrupt_probe as *const ();
    // SAFETY: 入口由本线程的 `JITModule` 持有（`machine_code` 的生命周期覆盖本次调用），
    // 签名与 `codegen::compile` 声明的一致；三个指针都指向本次调用存活的局部缓冲。
    let function: CompiledFn = unsafe { core::mem::transmute(machine.entry) };
    let tag = unsafe {
        function(
            locals.as_mut_ptr(),
            kinds.as_mut_ptr(),
            &mut out,
            globals.as_ptr(),
            context,
            interrupt,
        )
    };
    match tag {
        TAG_INT => Some(small_or_object(instance, out)),
        TAG_BOOL => Some(Value::Bool(out != 0)),
        // `TAG_FALLBACK`（以及任何越界标签）一律交回解释器：机器码没有写过帧。
        _ => None,
    }
}
