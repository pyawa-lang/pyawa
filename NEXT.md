# NEXT（2026-11-29 · A-4 P5c 收尾）

- **HEAD**：`647a7733`（round 320 前）· **工作区**：干净
- **主线／分支**：`main`（PR-only／squash-only）＋ `feat/*`；本片 `feat/a4-p5c-stateful`
- **本轮（round 320）**：有状态内建挂起
  - `print(file=user_obj)`：`NativePlan::Print` 逐段 `write`；递归 200／900、1200 可捕获
  - `dict.update(mapping)`：`keys()` 后 `__getitem__` 走 `NativePlan::DictUpdate`；kwargs 顺序保持
  - ABI 64／native=2 900；sep/end 顺序、返回值忽略、refcount 0
- **已采用**：P3/P3b（316）、P4b format（318）、E9-iter（319）、GET_ITER/生成器泄漏（314/315）
- **残留**：`str.join`／`list.extend` 等原生消费者（`list(it)` 同族）；`dict.update` 序列输入走既有 `advance`；`accumulate(initial=)`；coroutine/asyncgen；`min/max extreme`
- **下一轮候选**：A-4 收口审计；性能专项 W2/W3
- **工作流**：`/home/xcc/Coding/Pyawa/target/worktrees/p5c`；`-j4`；禁全量 debug workspace
