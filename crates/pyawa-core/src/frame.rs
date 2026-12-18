//! 帧（`docs/SPEC-bytecode.md` §9，**BC-42**…**BC-48**）。
//!
//! **BC-48**：帧必须是对象，且将来能在 Python 层观察（`BC-7`）。载荷按 `OM-40` 存**裸引用**，
//! 只在 `clear`／`traverse`／`dealloc` 里释放——所以帧本身带 `traverse`／`clear`、被标 `GC_TRACKED`
//! （`OM-12`：帧引用闭包 cell，而 cell 引用帧，是典型的环）。
//!
//! 本层只做**布局与托管**：值栈的进出、局部槽与 cell 槽、指令指针与异常表游标、可挂起状态。
//! 指令的**语义**由执行器（下一步）按 `BC-49` 的起步指令集实现。

include!("frame.rs.part01.rs");
include!("frame.rs.part02.rs");
include!("frame.rs.part03.rs");
include!("frame.rs.part04.rs");
include!("frame.rs.part05.rs");
include!("frame.rs.part06.rs");
include!("frame.rs.part07.rs");
include!("frame.rs.part08.rs");
include!("frame.rs.part09.rs");
include!("frame.rs.part10.rs");
include!("frame.rs.part11.rs");
include!("frame.rs.part12.rs");
include!("frame.rs.part13.rs");
include!("frame.rs.part14.rs");
include!("frame.rs.part15.rs");
include!("frame.rs.part16.rs");
include!("frame.rs.part17.rs");
include!("frame.rs.part18.rs");
include!("frame.rs.part19.rs");
include!("frame.rs.part20.rs");
include!("frame.rs.part21.rs");
include!("frame.rs.part22.rs");
include!("frame.rs.part23.rs");
include!("frame.rs.part24.impl01.rs");
include!("frame.rs.part24.impl02.rs");
include!("frame.rs.part25.rs");
include!("frame.rs.part26.rs");
include!("frame.rs.part27.rs");
include!("frame.rs.part28.rs");
include!("frame.rs.part29.rs");
include!("frame.rs.part30.rs");
