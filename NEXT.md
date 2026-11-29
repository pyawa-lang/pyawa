# NEXT（2026-11-29 · A-4 P4b format 挂起）

- **HEAD**：`837be4fd`（round 318 前）· **工作区**：干净
- **主线／分支**：`main`（PR-only／squash-only）＋ `feat/*`；本片 `feat/a4-p4b-format`
- **本轮（round 318）**：`format()`＋f-string `!s`/`!r`/`!a`/`__format__`
  - `CallCompletion::Text`（TextProtocol 扩 `Format`/`Ascii`）
  - format/spec/convert 的脚本 dunder 走挂起；`!a` 驱动侧 ASCII 转义
  - ABI 64 下 200／900、1200 可捕获；native=2 900
- **已采用**：P3/P3b（round 316）、GET_ITER/生成器泄漏（314/315）
- **残留**：`print(obj)`/`str.join`/百分号格式化等原生消费者内的文本回调（P5c/后续）；
  `list(it)` 原生消费；`accumulate(initial=)`；coroutine；`min/max extreme`；enumerate 急求值
- **下一轮候选**：P5c `print`/`dict`；其它原生格式化消费者；coroutine
- **工作流**：`/home/xcc/Coding/Pyawa/target/worktrees/p4b2`；`-j4`；禁全量 debug workspace
- **已采用（round 319）**：wasm E9 扩展覆盖 P3/P3b 迭代器族链（FilterLike／`starmap`／`accumulate`／混链 900 层不 trap；1200 可捕获）。
