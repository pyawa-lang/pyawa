//! **W10**：独立 `execute_engine` 循环（LightFrame）。
//!
//! 先只对**不触发挂起**的 opcode 组开放；调用/生成器/迭代器/异常组仍回落旧引擎。
//! 实验开关：`PYAWA_ENGINE=1`。

use super::*;
use super::light_frame::LightFrame;

pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PYAWA_ENGINE").is_some())
}

pub(crate) fn try_engine_call(
    instance: &Instance,
    code: &CodeObject,
    globals: NonNull<Header>,
    args: &[NonNull<Header>],
) -> Option<Result<NonNull<Header>, ExecError>> {
    if !enabled() {
        return None;
    }
    // 预扫：只允许不挂起的组。
    let mut scanner = Decoder::new(code.code());
    while let Ok(Some(instruction)) = scanner.next_instruction() {
        match instruction_term(instruction.opcode) {
            Some((group, _)) if engine_group_allowed(group) => {}
            _ => return None,
        }
    }
    let mut locals = code.take_frame_locals(code.nlocals());
    for (slot, value) in args.iter().enumerate() {
        // SAFETY: 参数由调用方持有，存活；轻量帧要自己一份。
        unsafe { instance.incref_object(value.as_ptr()) };
        locals[slot] = Some(*value);
    }
    let stack = code.take_frame_stack(code.stacksize());
    let cells = code.take_frame_cells(code.ncellvars() + code.nfreevars());
    // SAFETY: 函数持有 code 引用。
    let code_header = NonNull::from(code).cast::<Header>();
    let frame = LightFrame::new(
        code_header,
        locals,
        stack,
        cells,
        code.stacksize(),
        None,
        Some(globals),
    );
    crate::executor::quickening::ensure(instance, code);
    let plan = code.quick_plan_ptr().map(|plan| unsafe { &*plan });
    let mut decoder = Decoder::new(code.code());
    loop {
        let Ok(Some(instruction)) = decoder.next_instruction() else {
            return_buffers(instance, code, &frame);
            return None;
        };
        let Some((group, name)) = instruction_term(instruction.opcode) else {
            return_buffers(instance, code, &frame);
            return None;
        };
        if !engine_group_allowed(group) {
            return_buffers(instance, code, &frame);
            return None;
        }
        if let Some(plan) = plan {
            match crate::executor::quickening::try_block(instance, &frame, code, plan, instruction.offset, &mut decoder) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => {
                    return_buffers(instance, code, &frame);
                    return Some(Err(error));
                }
            }
            match crate::executor::quickening::try_execute(instance, &frame, code, plan, instruction.offset, &mut decoder) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => {
                    return_buffers(instance, code, &frame);
                    return Some(Err(error));
                }
            }
        }
        let oparg = instruction.oparg as usize;
        let result = match group {
            OpGroup::Locals => super::step_locals::step_locals(instance, &frame, code, oparg, instruction.opcode, name, false),
            OpGroup::Operators => super::step_operators::step_operators(instance, &frame, oparg, instruction.opcode, name),
            OpGroup::Attributes => super::step_attributes::step_attributes(instance, &frame, code, oparg, instruction.opcode, name),
            OpGroup::Names => super::step_names::step_names(instance, &frame, code, oparg, instruction.opcode, name),
            OpGroup::Jumps => super::step_jumps::step_jumps(instance, &frame, &mut decoder, &instruction, instruction.opcode, name),
            OpGroup::Misc => super::step_misc::step_misc(instance, &frame, oparg, name),
            OpGroup::Containers => super::step_containers::step_containers(instance, &frame, code, oparg, instruction.opcode, name),
            OpGroup::Checks => super::step_checks::step_checks(instance, &frame, oparg, instruction.opcode, name),
            _ => unreachable!("预扫已拒绝"),
        };
        match result {
            Ok(Step::Continue) => {}
            Ok(Step::Return(value)) => {
                let value = value_into_raw(instance, value);
                return_buffers(instance, code, &frame);
                return Some(Ok(value));
            }
            Ok(Step::Yield(_)) => {
                return_buffers(instance, code, &frame);
                return None;
            }
            Err(error) => {
                return_buffers(instance, code, &frame);
                return Some(Err(error));
            }
        }
    }
}

fn return_buffers(instance: &Instance, code: &CodeObject, frame: &LightFrame) {
    let (locals, stack, cells) = frame.finish(instance);
    code.return_frame_buffers(locals, stack, cells);
}

fn engine_group_allowed(group: OpGroup) -> bool {
    matches!(
        group,
        OpGroup::Locals
            | OpGroup::Operators
            | OpGroup::Attributes
            | OpGroup::Names
            | OpGroup::Jumps
            | OpGroup::Misc
            | OpGroup::Containers
            | OpGroup::Checks
    )
}
