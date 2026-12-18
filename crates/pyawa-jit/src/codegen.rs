//! 解码好的 [`Plan`] → Cranelift IR → 机器码函数（`docs/DESIGN-JIT.md` §7）。
//!
//! **投机整帧、零副作用**：生成代码只在寄存器／影子数组里算，**从不写 `Frame`**
//! （不写 locals、不压值栈、不改 ip）。守卫失败一律 `return 0`（[`TAG_FALLBACK`]），
//! Rust 侧看到 0 就让解释器从 `ip = 0` 原样重跑（`ADR-006` 两态契约 + `G4`）。
//!
//! 影子数组布局（每个槽两份 `i64`）：
//!
//! | 数组 | 内容 |
//! |---|---|
//! | `locals` | 局部槽的**载荷** |
//! | `kinds` | 局部槽的**种类字**：`0`＝int，`1`＝bool，`2`＝**未绑定** |
//!
//! 操作数栈同理：每个槽在生成代码里是一对 `(载荷, 种类字)` 的 SSA 变量。种类字是**数据**
//! 而不是编译期常量——这样 `STORE_FAST` 存一个局部、`LOAD_FAST` 再读回来时，`bool` 与 `int`
//! 的身份不会在半路丢掉（`True` 与 `1` 在参照里是**不同对象**，返回时必须还原）。
//!
//! 循环回边会调一次 Rust 侧的不透明回调（唯一用途是问 `Instance::interrupted()`）；
//! 生成代码手里只有一个**不透明指针**，不碰 `Instance`／`Header` 的任何布局（`OM-6`）。

include!("codegen.rs.part01.rs");
include!("codegen.rs.part02.rs");
include!("codegen.rs.part03.rs");
include!("codegen.rs.part04.rs");
include!("codegen.rs.part05.rs");
include!("codegen.rs.part06.rs");
include!("codegen.rs.part07.rs");
include!("codegen.rs.part08.rs");
include!("codegen.rs.part09.rs");
include!("codegen.rs.part10.rs");
include!("codegen.rs.part11.rs");
include!("codegen.rs.part12.rs");
include!("codegen.rs.part13.rs");
include!("codegen.rs.part14.rs");
include!("codegen.rs.part15.rs");
include!("codegen.rs.part16.rs");
include!("codegen.rs.part17.rs");
include!("codegen.rs.part18.rs");
include!("codegen.rs.part19.rs");
include!("codegen.rs.part20.rs");
include!("codegen.rs.part21.rs");
include!("codegen.rs.part22.rs");
include!("codegen.rs.part23.impl01.rs");
include!("codegen.rs.part23.impl02.rs");
