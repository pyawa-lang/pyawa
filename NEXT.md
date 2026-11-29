# NEXT（2026-11-29 · A-4 P3/P3b 收口）

- **HEAD**：`837be4fd`（round 317 前；P3/P3b #119／NEXT 修正 #121 已进 main）· **工作区**：干净

- **主线／分支**：`main`（PR-only／squash-only）＋ `feat/*`；本片 `feat/a4-p3b-remaining`
- **本轮（round 316）**：P3/P3b 收口
  - A 组纯链：`zip_longest`／`chain`／`pairwise`／`batched`／`cycle`（ChainTask worklist）
  - B 组回调链：`takewhile`／`dropwhile`／`filterfalse`／`starmap`／`accumulate`
  - FOR_ITER 续点＋`NativePlan::ChainNext`；A/B 各 5 族 for/next 200／900、1200 可捕获
  - **round 317（E9-iter）**：wasm E9 增加 P3/P3b 迭代器族链 900/1200 验收（纯测试/文档）
  - 混链 `takewhile(starmap)`／`starmap(accumulate)` 等；refcount 0
- **已采用（round 314／315）**：`GET_ITER` identity 与生成器构造/推进引用泄漏修复（PR #117／#118）
- **残留**：
  - `list(it)`／其他原生消费方未接迭代器推进挂起（只接 FOR_ITER／next）
  - `accumulate(initial=)` 关键字构造器未支持（既有忽略）
  - P5c（print/dict）、coroutine、`min/max` extreme、`format`／`__format__`
  - enumerate 仍既有急求值（结构不变）
- **下一轮候选**：`list(it)` 迭代器推进挂起／`accumulate(initial=)` 构造器／P5c
- **工作流**：`/home/xcc/Coding/Pyawa/target/worktrees/p3b2`；`-j4`；禁全量 debug workspace
