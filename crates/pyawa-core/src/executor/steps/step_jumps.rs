// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `executor` 的 `step_jumps` 域：跳转与条件跳转。
//!
//! 从 `execute` 的分派臂**原样搬来**；由 `executor.rs` 的分派按 opcode 组调用。

use super::*;

/// **第二层 JIT**：回边处尝试 loop-region。只有 `Completed` 才写回 locals/PC；
/// `Fallback` 保持帧原样，解释器从 target 继续；`Raised` 直接上抛。
fn try_region<'a>(
    instance: &'a Instance,
    frame: &Owned<'a, Frame>,
    instruction: &Instruction,
    target: usize,
    decoder: &mut Decoder,
) -> Result<(), ExecError> {
    if target >= instruction.offset {
        return Ok(());
    }
    let Some(hook) = instance.jit_region_entry() else {
        return Ok(());
    };
    let Some(code_header) = frame.get().code() else {
        return Ok(());
    };
    // SAFETY: 帧持有 code object 的强引用，存活到本次调用返回。
    let code = unsafe { &*code_header.as_ptr().cast::<CodeObject>() };
    match hook(instance, code, frame.get(), target) {
        crate::JitRegionOutcome::Completed { pc, locals } => {
            for (slot, value) in locals {
                let Some(header) = value.as_header(instance) else {
                    continue;
                };
                let new = instance.retain(header);
                match frame.get().set_local(slot, Some(new)) {
                    Ok(old) => {
                        if let Some(old) = old {
                            // SAFETY: 帧刚交出的旧值是一份引用。
                            unsafe { instance.release_object(old.as_ptr()) };
                        }
                    }
                    Err(
                        crate::FrameError::SlotOutOfRange { .. }
                        | crate::FrameError::StackOverflow { .. }
                        | crate::FrameError::StackUnderflow
                        | crate::FrameError::WrongSuspendState { .. },
                    ) => {
                        // SAFETY: 刚 retain 的新引用没有存进帧。
                        unsafe { instance.release_object(new.as_ptr()) };
                    }
                }
                drop(value);
            }
            decoder.set_position(pc);
        }
        crate::JitRegionOutcome::Fallback => {}
        crate::JitRegionOutcome::Raised(error) => return Err(error),
    }
    Ok(())
}

pub(super) fn step_jumps<'a>(instance: &'a Instance, frame: &Owned<'a, Frame>, decoder: &mut Decoder, instruction: &Instruction, opcode_number: u8, name: &str) -> Result<Step<'a>, ExecError> {
    match name {
                "JUMP_FORWARD" | "JUMP_BACKWARD" | "JUMP_BACKWARD_NO_INTERRUPT" => {
                    let target = instruction.jump_target().ok_or(ExecError::Unsupported {
                        opcode: opcode_number,
                        what: "BC-55：这条指令没有跳转目标",
                    })?;
                    decoder.set_position(target);
                    try_region(instance, frame, instruction, target, decoder)?;
                }
                "POP_JUMP_IF_TRUE" | "POP_JUMP_IF_FALSE" => {
                    let value = frame.get().pop(instance)?;
                    let truth = truthiness(instance, value, opcode_number);
                    release(instance, value);
                    let jump = truth? == (name == "POP_JUMP_IF_TRUE");
                    if jump {
                        let target = instruction.jump_target().ok_or(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "BC-55：这条指令没有跳转目标",
                        })?;
                        decoder.set_position(target);
                        try_region(instance, frame, instruction, target, decoder)?;
                    }
                }
                "POP_JUMP_IF_NONE" | "POP_JUMP_IF_NOT_NONE" => {
                    let value = frame.get().pop(instance)?;
                    // SAFETY: value 是刚出栈的存活对象。
                    let is_none = unsafe { value.as_ref() }.ty() == instance.singletons().none_type();
                    release(instance, value);
                    if is_none == (name == "POP_JUMP_IF_NONE") {
                        let target = instruction.jump_target().ok_or(ExecError::Unsupported {
                            opcode: opcode_number,
                            what: "BC-55：这条指令没有跳转目标",
                        })?;
                        decoder.set_position(target);
                        try_region(instance, frame, instruction, target, decoder)?;
                    }
                }
        _ => unreachable!("step_jumps 只接收本族的 opcode"),
    }
    Ok(Step::Continue)
}
