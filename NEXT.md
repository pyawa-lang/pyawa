# NEXT（2026-12-07 · 调用路径提速战役收尾／Darwin 闸门）

- **HEAD**：`f6ecc62`（round 335 已提交，详见 `docs/rounds/04-post-m6-01.md` round 335）
- **分支**：`perf/b-struct`（`archive/pre-call-fast`＝战役起点 tip；`archive/pre-b-struct`＝`fa9b4c85`）
- **上一战役**：`bench_general` 几何 1.12×（≤6×）
- **本战役**：通用 CALL／帧路径（少参数栈上参数、帧池重入、标签值穿透、超指令融合、GC 退避）
- **结果**：fib(26) 对 CPython **9.81×**（主门 ≤10× ✓，起点 18.75×）；sumr(900) **12.89×**（未达主门）
- **瓶颈（实测）**：深度 >64 帧池容量后每帧 Frame Box（含 locals/stack）仍走堆；sumr 深层 374 ns/调用 vs 浅层 186 ns
- **闸门**：`check.py` 20/20；`cargo check --workspace --all-targets` 0 警告；`cargo test --release --workspace` 仍 **3 个目标红**（`net_socketpair`／`path_resolution`／`socket_loopback_shapes`）⇒ `slowcheck` **未** 12/12
- **红的根因**：`platform_errno::HOST_ERRNO` 与 `_socket` 的 `INT_CONSTANTS` 是 **Linux 快照**（errno 名表 134／本机 108，异号 56，Linux 独有 45，Darwin 独有 19）；`SOL_SOCKET=1`／`SO_REUSEADDR=2` 让 Darwin 内核报 `EINVAL` ⇒ 不只是测试，`CM-20` 的宿主常量面在这台机器上就不对
- **下一步（待授权）**：按平台分臂（`platform_errno.rs` 用 `#[cfg]`；`pyawa-stdlib/src` 被 `T-CX-4` 禁该属性 ⇒ 用 `cfg!()` 选表）＋ errno 夹具分平台，属 ABI／语义改动
- **再下一步**：帧池分代扩容（大深度用例免每帧 Box）；Darwin memcheck＝Guard Malloc
