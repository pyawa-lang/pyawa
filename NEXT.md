# NEXT（2026-12-07 · 宿主常量表分平台完成／调用路径提速战役）

- **HEAD**：`859d9db`（round 336 已提交，详见 `docs/rounds/04-post-m6-01.md` round 335／336）
- **分支**：`perf/b-struct`（`archive/pre-call-fast`＝战役起点 tip；`archive/pre-b-struct`＝`fa9b4c85`）
- **上一战役**：`bench_general` 几何 1.12×（≤6×）
- **本战役**：通用 CALL／帧路径（少参数栈上参数、帧池重入、标签值穿透、超指令融合、GC 退避）
- **结果**：fib(26) 对 CPython **9.81×**（主门 ≤10× ✓，起点 18.75×）；sumr(900) **12.89×**（未达主门）
- **瓶颈（实测）**：深度 >64 帧池容量后每帧 Frame Box（含 locals/stack）仍走堆；sumr 深层 374 ns/调用 vs 浅层 186 ns
- **闸门**：`cargo test --release --workspace` **0 个红目标**；`cargo check --workspace --all-targets` 0 警告；`tests/ci/check.py` **20/20**；`tools/slowcheck.sh --release` **12/12 全绿**（墙钟 1005 s）
- **宿主常量面（round 336 已落地）**：`platform_errno`（errno 名表 Linux 134／Darwin 108，异号 56）与 `_socket` 常量（192 个整数名里 166 个异号；`BDADDR_*` 只有 Linux 有）都改成**两臂 ＋ 生成器只刷新本机那一臂**，`cfg!()` 选表（`T-CX-4` 禁 `#[cfg(target_os)]` 属性）；夹具／测试期望随平台分文件。顺带修掉一个真 bug：Darwin 上 `setsockopt(SOL_SOCKET, SO_REUSEADDR)` 原本拿到 Linux 号码 ⇒ 内核 `EINVAL`
- **下一步**：帧池分代扩容（大深度用例免每帧 Box，冲 sumr 主门）；Darwin memcheck＝Guard Malloc
- **如实边界**：Windows 仍沿用 Linux 臂（Winsock 选项号另一套，`net_windows.rs` 按名字翻译；本片不承诺 Windows 的数字面）
