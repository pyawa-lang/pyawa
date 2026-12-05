# NEXT（2026-12-05 · W5 收口，待合入）

- **HEAD**：`7540f3f7`（main；W4 合并）· **W5 分支**：`perf/w5-general`（未 push／未 PR）
- **本轮（round 325）**：W5 通用提速收口
  - 预解码 IR、跨实例属性 IC、`LOAD_NAME/STORE_NAME` IC、incref 快路、原生循环延迟绑定、共享布局、帧缓冲池
  - 普通微基准整体 **−26%**；bench_hot 几何 **0.56×**（≤2.0×）
- **已达成**：bench_hot ≤2.0×；普通微基准整体 ≥20%；check.py 20/20、slowcheck 12/12、conformance 411
- **未合入**：W5 分支待审／PR；Frame 对象池、LocalsPlus、borrowed 栈槽实测否决或未做
- **下一步**：审 W5 分支并开 PR；之后再做 Frame/CALL 结构性快路
- **工作流**：`/home/xcc/Coding/Pyawa/.agents/worktrees/perf/w5-general`；`-j4`；禁全量 debug workspace
