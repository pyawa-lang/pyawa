#!/usr/bin/env node
// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-FileCopyrightText: 2026 hyhpdyr
// SPDX-License-Identifier: MIT OR Apache-2.0
// **E9 验收：A-4 深链在 wasm 上不吃宿主引擎调用栈（`PLAN §12.21 E9`／`§12.22`）**。
//
// round 291 spike（Node v24.22.1）实测：wasm 上约 500–600 层 **Python→内建→Python 回调**
// 就 `RangeError: Maximum call stack size exceeded`（trap、不可捕获，2/4/8 MiB wasm 栈同样）。
// A-4 P0–P4 把下列路径改成**堆上挂起内核**（用户调用交回同一 `execute_stack` 驱动）：
//
//   a) 用户 `__eq__` 递归链（P1：rich compare 全族；`==` 每层派发到用户 dunder）；
//   b) `for x in gen` 嵌套生成器链（P3c：生成器作迭代器走委托帧）；
//   c) 嵌套 `map` 链（P3／A-3：专用迭代器链用堆上显式 worklist）；
//   d) 用户 `__repr__` 递归链（P4：`repr()` 的用户文本 dunder 走 `CallCompletion::Text`）。
//   e) **P5a key 链**：`sorted([n], key=…)`／`list.sort(key=…)`／`min`／`max` 的**用户 key**
//      里再嵌套同类调用（key 回调走挂起内核；P5a round 308 起）；
//   f) **P5b 比较链**：`sorted([N(n), N(n)])`／`list.sort()` 的**用户 `__lt__`** 里再嵌套
//      `sorted([N(n-1), N(n-1)])`（比较回调走显式排序驱动；P5b round 311 起）。
//   g) **P3/P3b 迭代器族链**：`takewhile`／`dropwhile`／`filterfalse` 嵌套（`for` 与 `next`
//      两出口）、嵌套 `starmap`／`accumulate`、以及 `takewhile(…, starmap(…))`／
//      `starmap(…, accumulate(…))` 混链（`ChainPlan` 挂起；P3/P3b round 316 起）。
//
// 本验收：wasm release 产物上 **深度 900** 上述各链全部成功、不 trap；**深度 1200** 各链都抛
// **可捕获** `RecursionError`（不是 `RangeError`／trap），且实例随后仍可用。
// **未覆盖**：P5c（`print`／`dict` 等其它有状态内建）、`min`／`max` 的**比较**回调、`list(it)`
// 等**原生消费方**（仍直接消费迭代器）、`format`／f-string、`coroutine`／`await`。
//
// 用法：node tests/wasm/e9_a4_recursion.js [wasm 路径]
'use strict';

const fs = require('fs');
const path = require('path');

const PA_OK = 0;
const DEPTH_OK = 900;
const DEPTH_GUARD = 1200;

function fail(message) {
  console.error(`E9 FAIL: ${message}`);
  process.exit(1);
}

function main() {
  const wasmPath =
    process.argv[2] ||
    path.join(__dirname, '..', '..', 'target', 'wasm32-unknown-unknown', 'release', 'pyawa_runtime.wasm');
  if (!fs.existsSync(wasmPath)) fail(`找不到 wasm 产物：${wasmPath}`);

  const imports = {
    pyawa_host: {
      // JIT 未启用（真宿主见 E10 `e10_js_jit.js`）：编译一律拒绝、执行一律回落。
      pa_host_jit_compile: () => 1,
      pa_host_jit_run: () => 0,
      pa_host_slot_call: () => 6,
      clock_now_ns: () => 0n,
      clock_monotonic_ns: () => 0n,
      clock_sleep_ns: () => {},
      fs_write: () => 0,
    },
  };
  let wasm;
  try {
    wasm = new WebAssembly.Instance(new WebAssembly.Module(fs.readFileSync(wasmPath)), imports).exports;
  } catch (error) {
    fail(`wasm 实例化失败（import／编译面？）：${error && error.stack ? error.stack : error}`);
  }
  const bytes = () => new Uint8Array(wasm.memory.buffer);
  const view = () => new DataView(wasm.memory.buffer);

  function cstr(text) {
    const raw = Buffer.from(text, 'utf8');
    const len = raw.length + 1;
    const ptr = wasm.pyawa_wasm_alloc(len);
    if (!ptr) throw new Error('pyawa_wasm_alloc 失败');
    bytes().set(raw, ptr);
    bytes()[ptr + raw.length] = 0;
    return { ptr, len };
  }
  function freeCString(handle) {
    wasm.pyawa_wasm_free(handle.ptr, handle.len);
  }
  const errorMessage = (state) => {
    const ptr = wasm.pa_errmsg(state);
    if (!ptr) return '';
    const mem = bytes();
    let end = ptr;
    while (mem[end] !== 0) end += 1;
    return Buffer.from(mem.slice(ptr, end)).toString('utf8');
  };
  function exec(state, source) {
    const sourceHandle = cstr(source);
    const chunkHandle = cstr('<e9>');
    const modeHandle = cstr('python');
    let rc;
    try {
      rc = wasm.pa_exec_string(state, sourceHandle.ptr, -1, chunkHandle.ptr, modeHandle.ptr, 0) | 0;
    } catch (error) {
      // trap（RangeError／RuntimeError）会从这里冒出来：必须当成 **不是可捕获 RecursionError** 报告。
      freeCString(sourceHandle);
      freeCString(chunkHandle);
      freeCString(modeHandle);
      throw new Error(`wasm trap（不是可捕获的 Python 异常）：${error && error.stack ? error.stack : error}`);
    }
    freeCString(sourceHandle);
    freeCString(chunkHandle);
    freeCString(modeHandle);
    return { rc, message: errorMessage(state) };
  }
  function globalInt(state, name) {
    const nameHandle = cstr(name);
    const rc = wasm.pa_getglobal(state, nameHandle.ptr) | 0;
    freeCString(nameHandle);
    if (rc !== PA_OK) fail(`pa_getglobal(${name}) => ${rc}: ${errorMessage(state)}`);
    const out = wasm.pyawa_wasm_alloc(8);
    try {
      const status = wasm.pa_tointeger(state, -1, out) | 0;
      wasm.pa_pop(state, 1);
      if (status !== PA_OK) fail(`pa_tointeger(${name}) => ${status}`);
      return Number(view().getBigInt64(out, true));
    } finally {
      wasm.pyawa_wasm_free(out, 8);
    }
  }

  const state = wasm.paL_newstate();
  if (!state) fail('paL_newstate 返回 NULL');

  // 四条链的 900 层成功（结果写进全局）；1200 层用**显式 try/except RecursionError** 捕获；
  // 之后再用 30 层小链验证实例仍可用（不是"catch 完就坏了"）。
  const source = [
    'from itertools import takewhile, dropwhile, filterfalse, starmap, accumulate',
    '',
    'def keep_any(x):',
    '    return True',
    '',
    'def keep_first(x):',
    '    return x == 0',
    '',
    'def keep_none(x):',
    '    return False',
    '',
    'def filterlike(n):',
    '    it = [0, 1, 2]',
    '    kinds = 0',
    '    while kinds < n:',
    '        it = takewhile(keep_any, it)',
    '        kinds += 1',
    '        if kinds >= n:',
    '            break',
    '        it = dropwhile(keep_first, it)',
    '        kinds += 1',
    '        if kinds >= n:',
    '            break',
    '        it = filterfalse(keep_none, it)',
    '        kinds += 1',
    '    return it',
    '',
    'def filterlike_for_ok(n):',
    '    count = 0',
    '    for x in filterlike(n):',
    '        count += 1',
    '    return int(count >= 1)',
    '',
    'def filterlike_next_ok(n):',
    '    next(filterlike(n))',
    '    return 1',
    '',
    'def sm_step(a, b):',
    '    return ((a + b) % 1000003, (a - b) % 1000003)',
    '',
    'def starmap_chain(n):',
    '    it = [(1, 2)]',
    '    for _ in range(n):',
    '        it = starmap(sm_step, it)',
    '    return it',
    '',
    'def starmap_for_ok(n):',
    '    count = 0',
    '    for x in starmap_chain(n):',
    '        count += 1',
    '    return int(count >= 1)',
    '',
    'def starmap_next_ok(n):',
    '    next(starmap_chain(n))',
    '    return 1',
    '',
    'def ac_step(acc, pair):',
    '    return ((acc[0] + pair[0]) % 1000003, (acc[1] + pair[1]) % 1000003)',
    '',
    'def accumulate_chain(n):',
    '    it = [(1, 2)]',
    '    for _ in range(n):',
    '        it = accumulate(it, ac_step)',
    '    return it',
    '',
    'def accumulate_for_ok(n):',
    '    count = 0',
    '    for x in accumulate_chain(n):',
    '        count += 1',
    '    return int(count >= 1)',
    '',
    'def accumulate_next_ok(n):',
    '    next(accumulate_chain(n))',
    '    return 1',
    '',
    'def mix_take_starmap_ok(n):',
    '    next(takewhile(keep_any, starmap_chain(n)))',
    '    return 1',
    '',
    'def mix_starmap_accumulate_ok(n):',
    '    next(starmap(lambda a, b: (a, b), accumulate_chain(n)))',
    '    return 1',
    '',
    'def nested_key(x):',
    '    if x <= 0:',
    '        return 0',
    '    return len(sorted([x - 1], key=nested_key))',
    '',
    'def key_listsort_ok(n):',
    '    data = [n]',
    '    data.sort(key=nested_key)',
    '    return int(len(data) == 1)',
    '',
    'def key_min_ok(n):',
    '    return int(min([n], key=nested_key) == n)',
    '',
    'def key_max_ok(n):',
    '    return int(max([n], key=nested_key) == n)',
    '',
    'class N:',
    '    def __init__(self, depth):',
    '        self.depth = depth',
    '    def __lt__(self, other):',
    '        if self.depth <= 0 or other.depth <= 0:',
    '            return True',
    '        sorted([N(self.depth - 1), N(self.depth - 1)])',
    '        return True',
    '',
    'def cmp_sorted_ok(n):',
    '    sorted([N(n), N(n)])',
    '    return 1',
    '',
    'def cmp_listsort_ok(n):',
    '    data = [N(n), N(n)]',
    '    data.sort()',
    '    return 1',
    '',
    'def eq_chain(n):',
    '    class N:',
    '        def __init__(self, child):',
    '            self.child = child',
    '        def __eq__(self, other):',
    '            if self.child is None:',
    '                return True',
    '            return self.child == other.child',
    '    node = N(None)',
    '    for _ in range(n):',
    '        node = N(node)',
    '    return node',
    '',
    'def gen_chain(n):',
    '    def chain(k):',
    '        if k == 0:',
    '            yield 0',
    '        else:',
    '            for x in chain(k - 1):',
    '                yield x',
    '    return chain(n)',
    '',
    'def map_chain(n):',
    '    def inc(x):',
    '        return x + 1',
    '    it = [0]',
    '    for _ in range(n):',
    '        it = map(inc, it)',
    '    return it',
    '',
    'def repr_chain(n):',
    '    class R:',
    '        def __init__(self, child):',
    '            self.child = child',
    '        def __repr__(self):',
    '            if self.child is None:',
    '                return "R()"',
    '            return "R(" + repr(self.child) + ")"',
    '    node = R(None)',
    '    for _ in range(n):',
    '        node = R(node)',
    '    return node',
    '',
    `eq900 = int(eq_chain(${DEPTH_OK}) == eq_chain(${DEPTH_OK}))`,
    `gen900 = int(sum(gen_chain(${DEPTH_OK})) == 0)`,
    `map900 = int(next(map_chain(${DEPTH_OK})) == ${DEPTH_OK})`,
    `repr900 = int(len(repr(repr_chain(${DEPTH_OK}))) == ${3 + 3 * DEPTH_OK})`,
    `key_sorted900 = int(len(sorted([${DEPTH_OK}], key=nested_key)) == 1)`,
    `key_listsort900 = key_listsort_ok(${DEPTH_OK})`,
    `key_min900 = key_min_ok(${DEPTH_OK})`,
    `key_max900 = key_max_ok(${DEPTH_OK})`,
    `cmp_sorted900 = cmp_sorted_ok(${DEPTH_OK})`,
    `cmp_listsort900 = cmp_listsort_ok(${DEPTH_OK})`,
    `iter_filter_for900 = filterlike_for_ok(${DEPTH_OK})`,
    `iter_filter_next900 = filterlike_next_ok(${DEPTH_OK})`,
    `iter_starmap_for900 = starmap_for_ok(${DEPTH_OK})`,
    `iter_starmap_next900 = starmap_next_ok(${DEPTH_OK})`,
    `iter_accum_for900 = accumulate_for_ok(${DEPTH_OK})`,
    `iter_accum_next900 = accumulate_next_ok(${DEPTH_OK})`,
    `iter_mix_take_starmap900 = mix_take_starmap_ok(${DEPTH_OK})`,
    `iter_mix_starmap_accum900 = mix_starmap_accumulate_ok(${DEPTH_OK})`,
    '',
    'eq1200 = 0',
    'try:',
    `    eq_chain(${DEPTH_GUARD}) == eq_chain(${DEPTH_GUARD})`,
    'except RecursionError:',
    '    eq1200 = 1',
    '',
    'gen1200 = 0',
    'try:',
    `    sum(gen_chain(${DEPTH_GUARD}))`,
    'except RecursionError:',
    '    gen1200 = 1',
    '',
    'map1200 = 0',
    'try:',
    `    next(map_chain(${DEPTH_GUARD}))`,
    'except RecursionError:',
    '    map1200 = 1',
    '',
    'repr1200 = 0',
    'try:',
    `    repr(repr_chain(${DEPTH_GUARD}))`,
    'except RecursionError:',
    '    repr1200 = 1',
    '',
    'key_sorted1200 = 0',
    'try:',
    `    sorted([${DEPTH_GUARD}], key=nested_key)`,
    'except RecursionError:',
    '    key_sorted1200 = 1',
    '',
    'key_listsort1200 = 0',
    'try:',
    `    key_listsort_ok(${DEPTH_GUARD})`,
    'except RecursionError:',
    '    key_listsort1200 = 1',
    '',
    'key_min1200 = 0',
    'try:',
    `    key_min_ok(${DEPTH_GUARD})`,
    'except RecursionError:',
    '    key_min1200 = 1',
    '',
    'key_max1200 = 0',
    'try:',
    `    key_max_ok(${DEPTH_GUARD})`,
    'except RecursionError:',
    '    key_max1200 = 1',
    '',
    'cmp_sorted1200 = 0',
    'try:',
    `    cmp_sorted_ok(${DEPTH_GUARD})`,
    'except RecursionError:',
    '    cmp_sorted1200 = 1',
    '',
    'cmp_listsort1200 = 0',
    'try:',
    `    cmp_listsort_ok(${DEPTH_GUARD})`,
    'except RecursionError:',
    '    cmp_listsort1200 = 1',
    '',
    'iter_filter_for1200 = 0',
    'try:',
    `    filterlike_for_ok(${DEPTH_GUARD})`,
    'except RecursionError:',
    '    iter_filter_for1200 = 1',
    '',
    'iter_filter_next1200 = 0',
    'try:',
    `    filterlike_next_ok(${DEPTH_GUARD})`,
    'except RecursionError:',
    '    iter_filter_next1200 = 1',
    '',
    'iter_starmap_for1200 = 0',
    'try:',
    `    starmap_for_ok(${DEPTH_GUARD})`,
    'except RecursionError:',
    '    iter_starmap_for1200 = 1',
    '',
    'iter_starmap_next1200 = 0',
    'try:',
    `    starmap_next_ok(${DEPTH_GUARD})`,
    'except RecursionError:',
    '    iter_starmap_next1200 = 1',
    '',
    'iter_accum_for1200 = 0',
    'try:',
    `    accumulate_for_ok(${DEPTH_GUARD})`,
    'except RecursionError:',
    '    iter_accum_for1200 = 1',
    '',
    'iter_accum_next1200 = 0',
    'try:',
    `    accumulate_next_ok(${DEPTH_GUARD})`,
    'except RecursionError:',
    '    iter_accum_next1200 = 1',
    '',
    'iter_mix_take_starmap1200 = 0',
    'try:',
    `    mix_take_starmap_ok(${DEPTH_GUARD})`,
    'except RecursionError:',
    '    iter_mix_take_starmap1200 = 1',
    '',
    'iter_mix_starmap_accum1200 = 0',
    'try:',
    `    mix_starmap_accumulate_ok(${DEPTH_GUARD})`,
    'except RecursionError:',
    '    iter_mix_starmap_accum1200 = 1',
    '',
    'after_eq = int(eq_chain(30) == eq_chain(30))',
    'after_gen = int(sum(gen_chain(30)) == 0)',
    'after_map = int(next(map_chain(30)) == 30)',
    'after_repr = int(len(repr(repr_chain(30))) == 93)',
    'after_key = int(len(sorted([30], key=nested_key)) == 1 and key_listsort_ok(30) and key_min_ok(30) and key_max_ok(30))',
    'after_cmp = int(cmp_sorted_ok(30) and cmp_listsort_ok(30))',
    'after_iter = int(filterlike_for_ok(30) and filterlike_next_ok(30) and starmap_next_ok(30) and accumulate_next_ok(30))',
  ].join('\n');

  let run;
  try {
    run = exec(state, source);
  } catch (error) {
    fail(error.message);
  }
  if (run.rc !== PA_OK) fail(`脚本执行失败 rc=${run.rc}: ${run.message}`);

  const expected = [
    ['eq900', 1],
    ['gen900', 1],
    ['map900', 1],
    ['repr900', 1],
    ['eq1200', 1],
    ['gen1200', 1],
    ['map1200', 1],
    ['repr1200', 1],
    ['after_eq', 1],
    ['after_gen', 1],
    ['after_map', 1],
    ['after_repr', 1],
    ['key_sorted900', 1],
    ['key_listsort900', 1],
    ['key_min900', 1],
    ['key_max900', 1],
    ['key_sorted1200', 1],
    ['key_listsort1200', 1],
    ['key_min1200', 1],
    ['key_max1200', 1],
    ['after_key', 1],
    ['cmp_sorted900', 1],
    ['cmp_listsort900', 1],
    ['cmp_sorted1200', 1],
    ['cmp_listsort1200', 1],
    ['after_cmp', 1],
    ['iter_filter_for900', 1],
    ['iter_filter_next900', 1],
    ['iter_starmap_for900', 1],
    ['iter_starmap_next900', 1],
    ['iter_accum_for900', 1],
    ['iter_accum_next900', 1],
    ['iter_mix_take_starmap900', 1],
    ['iter_mix_starmap_accum900', 1],
    ['iter_filter_for1200', 1],
    ['iter_filter_next1200', 1],
    ['iter_starmap_for1200', 1],
    ['iter_starmap_next1200', 1],
    ['iter_accum_for1200', 1],
    ['iter_accum_next1200', 1],
    ['iter_mix_take_starmap1200', 1],
    ['iter_mix_starmap_accum1200', 1],
    ['after_iter', 1],
  ];
  const labels = {
    eq900: `${DEPTH_OK} 层用户 __eq__ 链应成功（不 trap）`,
    gen900: `${DEPTH_OK} 层 for x in gen 嵌套生成器链应成功（不 trap）`,
    map900: `${DEPTH_OK} 层嵌套 map 链应成功（不 trap）`,
    repr900: `${DEPTH_OK} 层用户 __repr__ 链应成功（不 trap）`,
    eq1200: `${DEPTH_GUARD} 层用户 __eq__ 链应抛可捕获 RecursionError`,
    gen1200: `${DEPTH_GUARD} 层生成器链应抛可捕获 RecursionError`,
    map1200: `${DEPTH_GUARD} 层 map 链应抛可捕获 RecursionError`,
    repr1200: `${DEPTH_GUARD} 层用户 __repr__ 链应抛可捕获 RecursionError`,
    after_eq: 'RecursionError 之后实例仍应可用（30 层 __eq__）',
    after_gen: 'RecursionError 之后实例仍应可用（30 层生成器链）',
    after_map: 'RecursionError 之后实例仍应可用（30 层 map 链）',
    after_repr: 'RecursionError 之后实例仍应可用（30 层 __repr__）',
    key_sorted900: `${DEPTH_OK} 层 sorted(key=递归 key) 应成功（不 trap）`,
    key_listsort900: `${DEPTH_OK} 层 list.sort(key=递归 key) 应成功（不 trap）`,
    key_min900: `${DEPTH_OK} 层 min(key=递归 key) 应成功（不 trap）`,
    key_max900: `${DEPTH_OK} 层 max(key=递归 key) 应成功（不 trap）`,
    key_sorted1200: `${DEPTH_GUARD} 层 sorted(key=递归 key) 应抛可捕获 RecursionError`,
    key_listsort1200: `${DEPTH_GUARD} 层 list.sort(key=递归 key) 应抛可捕获 RecursionError`,
    key_min1200: `${DEPTH_GUARD} 层 min(key=递归 key) 应抛可捕获 RecursionError`,
    key_max1200: `${DEPTH_GUARD} 层 max(key=递归 key) 应抛可捕获 RecursionError`,
    after_key: 'RecursionError 之后实例仍应可用（30 层 key 链）',
    cmp_sorted900: `${DEPTH_OK} 层 sorted 用户 __lt__ 递归链应成功（不 trap）`,
    cmp_listsort900: `${DEPTH_OK} 层 list.sort 用户 __lt__ 递归链应成功（不 trap）`,
    cmp_sorted1200: `${DEPTH_GUARD} 层 sorted 比较链应抛可捕获 RecursionError`,
    cmp_listsort1200: `${DEPTH_GUARD} 层 list.sort 比较链应抛可捕获 RecursionError`,
    after_cmp: 'RecursionError 之后实例仍应可用（30 层比较链）',
    iter_filter_for900: `${DEPTH_OK} 层 takewhile/dropwhile/filterfalse 链 for 出口应成功（不 trap）`,
    iter_filter_next900: `${DEPTH_OK} 层 takewhile/dropwhile/filterfalse 链 next 出口应成功（不 trap）`,
    iter_starmap_for900: `${DEPTH_OK} 层嵌套 starmap 链 for 出口应成功（不 trap）`,
    iter_starmap_next900: `${DEPTH_OK} 层嵌套 starmap 链 next 出口应成功（不 trap）`,
    iter_accum_for900: `${DEPTH_OK} 层嵌套 accumulate 链 for 出口应成功（不 trap）`,
    iter_accum_next900: `${DEPTH_OK} 层嵌套 accumulate 链 next 出口应成功（不 trap）`,
    iter_mix_take_starmap900: `${DEPTH_OK} 层 takewhile(starmap(…)) 混链应成功（不 trap）`,
    iter_mix_starmap_accum900: `${DEPTH_OK} 层 starmap(accumulate(…)) 混链应成功（不 trap）`,
    iter_filter_for1200: `${DEPTH_GUARD} 层 filterlike for 链应抛可捕获 RecursionError`,
    iter_filter_next1200: `${DEPTH_GUARD} 层 filterlike next 链应抛可捕获 RecursionError`,
    iter_starmap_for1200: `${DEPTH_GUARD} 层 starmap for 链应抛可捕获 RecursionError`,
    iter_starmap_next1200: `${DEPTH_GUARD} 层 starmap next 链应抛可捕获 RecursionError`,
    iter_accum_for1200: `${DEPTH_GUARD} 层 accumulate for 链应抛可捕获 RecursionError`,
    iter_accum_next1200: `${DEPTH_GUARD} 层 accumulate next 链应抛可捕获 RecursionError`,
    iter_mix_take_starmap1200: `${DEPTH_GUARD} 层 takewhile(starmap(…)) 混链应抛可捕获 RecursionError`,
    iter_mix_starmap_accum1200: `${DEPTH_GUARD} 层 starmap(accumulate(…)) 混链应抛可捕获 RecursionError`,
    after_iter: 'RecursionError 之后实例仍应可用（30 层迭代器族链）',
  };
  const values = {};
  for (const [name, want] of expected) {
    values[name] = globalInt(state, name);
    if (values[name] !== want) {
      fail(`${labels[name]}：${name}=${values[name]}（期望 ${want}）\n  全局：${JSON.stringify(values)}`);
    }
  }

  // 同一实例再来一次小脚本：确认 1200 层的 RecursionError 没把实例搞坏。
  const second = exec(
    state,
    'post = int(eq_chain(10) == eq_chain(10) and len(sorted([10], key=nested_key)) == 1 and cmp_sorted_ok(10) and filterlike_next_ok(10) and starmap_next_ok(10))'
  );
  if (second.rc !== PA_OK) fail(`RecursionError 之后第二次 pa_exec_string 失败 rc=${second.rc}: ${second.message}`);
  if (globalInt(state, 'post') !== 1) fail('RecursionError 之后第二次 pa_exec_string 结果不对');

  // SAFETY: state 由 paL_newstate 交出、只销毁一次。
  wasm.pa_destroy(state);
  console.log(
    `E9 PASS: wasm A-4 深链 ${DEPTH_OK} 层成功（compare／gen-for／map／repr／P5a key／P5b cmp／iter-family 全部不 trap），` +
      `${DEPTH_GUARD} 层可捕获 RecursionError 且实例仍可用`
  );
}

main();
