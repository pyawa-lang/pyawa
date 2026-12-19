#!/usr/bin/env node
// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
// **E10 验收：wasm 目标的 JIT**（默认 wasm-to-wasm；A 案 JS 源码在 `js-source-jit` feature 后）。
//
// 两件事：
//   1. **`G1` 语义零变化**：同一段脚本「JIT 关」与「JIT 开」各跑一遍，比 `rc`／`pa_errmsg`／
//      stdout／stderr **逐字节相同**（含溢出回落、未绑定局部、中断三条守卫路径）。
//   2. **性能门**：整帧整数循环上，JIT 的每轮耗时必须 **≤ 解释器的 1/3**。
//
// 用法：node tests/wasm/e10_js_jit.js [wasm 路径]
// 缺省：target/wasm32-unknown-unknown/release/pyawa_runtime.wasm
//
// 依赖 `crates/pyawa-jit/js/pyawa-jit.js`（真宿主库：`new Function` ＋ 视图重建）。

'use strict';

const fs = require('fs');
const path = require('path');

const { createJit } = require('../../crates/pyawa-jit/js/pyawa-jit.js');

const PA_OK = 0;

// P2：验证可选 wasm 优化 hook 被调用；identity 不改变字节，只测接口/回归。
let optimizeCalls = 0;
let optimizeMs = 0;
globalThis.PyawaJitOptimizeWasm = function (bytes) {
  optimizeCalls += 1;
  return bytes;
};

/**
 * P2 可选：`PYAWA_BINARYEN=1` 时用 Binaryen.js 真实优化生成模块。
 * 需要先 `npm install --no-save binaryen`；默认走 identity，保证 CI 无额外依赖。
 */
function installBinaryenHook(binaryen) {
  globalThis.PyawaJitOptimizeWasm = function (bytes) {
    optimizeCalls += 1;
    const started = Date.now();
    const module = binaryen.readBinary(bytes);
    binaryen.setOptimizeLevel(2);
    module.optimize();
    const optimized = module.emitBinary();
    module.dispose();
    optimizeMs += Date.now() - started;
    return optimized;
  };
}

function fail(message) {
  console.error(`E10 FAIL: ${message}`);
  process.exit(1);
}

/** 一段测试脚本：`source` 跑完应有确定输出（无随机、无时间）。 */
const PROGRAMS = [
  {
    name: 'loop_sum',
    expect: 'run',
    source: [
      'def loop(n):',
      '    total = 0',
      '    i = 0',
      '    while i < n:',
      '        total = total + i',
      '        i = i + 1',
      '    return total',
      'print(loop(5000))',
    ].join('\n'),
  },
  {
    name: 'countdown_if',
    // `else` 会发 `JUMP_FORWARD`；两条分支都要算到。
    expect: 'run',
    source: [
      'def countdown(n):',
      '    acc = 0',
      '    i = n',
      '    while i > 0:',
      '        if i < 10:',
      '            acc = acc + 2',
      '        else:',
      '            acc = acc + 1',
      '        i = i - 1',
      '    return acc',
      'print(countdown(20))',
    ].join('\n'),
  },
  {
    name: 'bool_result',
    // `bool` 只从比较里来（v1 的 `LOAD_CONST` 不收 `True`／`False` 单例）。
    expect: 'run',
    source: [
      'def check(n):',
      '    i = 0',
      '    seen = i > 0',
      '    while i < n:',
      '        if i > 2:',
      '            seen = i > 2',
      '        i = i + 1',
      '    return seen',
      'print(check(5))',
      'print(check(1))',
    ].join('\n'),
  },
  {
    name: 'overflow_multiply',
    // 小循环不编译区域；溢出乘法对象路径回落，结果必须与关态相同。
    expect: 'fallback',
    source: [
      'def growth(n):',
      '    x = 1',
      '    i = 0',
      '    while i < n:',
      '        x = x * 2',
      '        i = i + 1',
      '    return x',
      'print(growth(63))',
    ].join('\n'),
  },
  {
    name: 'unbound_local',
    // 循环体读到未绑定的 `total` ⇒ 生成代码回落，由解释器抛 `UnboundLocalError`。
    expect: 'fallback',
    source: [
      'def broken(n):',
      '    i = 0',
      '    while i < n:',
      '        total = total + i',
      '        i = i + 1',
      '    return 0',
      'broken(3)',
    ].join('\n'),
  },
  {
    name: 'bitwise_divmod',
    expect: 'run',
    source: [
      'def mix(n):',
      '    i = 0',
      '    acc = 0',
      '    while i < n:',
      '        acc = acc + (i & 1) + (i | 2) + (i ^ 3)',
      '        acc = acc + ((-7) // 3) + ((-7) % 3)',
      '        acc = (acc << 1) >> 1',
      '        i = i + 1',
      '    return acc',
      'print(mix(6))',
    ].join('\n'),
  },
  {
    name: 'int32_mask',
    // 小循环不编译区域；溢出路径回落，结果必须一致。
    expect: 'fallback',
    source: [
      'def mask(n):',
      '    x = 1',
      '    i = 0',
      '    while i < n:',
      '        x = x << 1',
      '        i = i + 1',
      '    return x & 255',
      'print(mask(64))',
    ].join('\n'),
  },
  {
    name: 'call_global_user',
    // 用户全局函数：入口把 globals 数组里的对象指针动态加载（重绑也正确）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def show(x):',
      '    print(x)',
      'def run(n):',
      '    s = 0',
      '    i = 0',
      '    while i < n:',
      '        s = s + i',
      '        i = i + 1',
      '    show(s)',
      '    return 0',
      'print(run(4))',
    ].join('\n'),
  },
  {
    name: 'call_discard_global',
    // 全局内建 print 的丢弃调用：入口守卫 builtin 身份；B 编译，A 回落。
    expect: 'run',
    source: [
      'def run(n):',
      '    s = 0',
      '    i = 0',
      '    while i < n:',
      '        s = s + i',
      '        i = i + 1',
      '    print(s)',
      '    return 0',
      'print(run(4))',
    ].join('\n'),
  },
  {
    name: 'call_discard_local',
    // 丢弃结果后返回局部 int（调用前先守卫局部 kind，对象局部在调用前回落）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def show(x):',
      '    print(x)',
      'def run(n, f):',
      '    s = 0',
      '    i = 0',
      '    while i < n:',
      '        s = s + i',
      '        i = i + 1',
      '    f(s)',
      '    return s',
      'print(run(4, show))',
    ].join('\n'),
  },
  {
    name: 'call_discard',
    // 非尾调用但丢弃结果：f(x); return 0（调用后只剩常量返回）。B 编译，A 回落。
    expect: 'run',
    source: [
      'def show(x):',
      '    print(x)',
      'def run(n, f):',
      '    s = 0',
      '    i = 0',
      '    while i < n:',
      '        s = s + i',
      '        i = i + 1',
      '    f(s)',
      '    return 0',
      'print(run(4, show))',
    ].join('\n'),
  },
  {
    name: 'call_tail_store',
    // `result = f(x); return result` 尾化：删掉 STORE/LOAD，CALL 变尾调用。
    expect: 'run',
    source: [
      'def twice(x):',
      '    return x + x',
      'def apply(f, x):',
      '    n = 1',
      '    while n > 0:',
      '        n = n - 1',
      '    result = f(x)',
      '    return result',
      'print(apply(twice, 21))',
    ].join('\n'),
  },
  {
    name: 'minmax3',
    // min/max 三参（CALL 3）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def work(n):',
      '    s = 0',
      '    i = 0',
      '    while i < n:',
      '        s = s + min(i, 3, 5) + max(i, 2, 4)',
      '        i = i + 1',
      '    return s',
      'print(work(6))',
    ].join('\n'),
  },
  {
    name: 'conv',
    // 纯内建 int/ord/bool；bool 结果是 bool kind。B 编译，A 回落。
    expect: 'run',
    source: [
      'def work(x, ch):',
      '    s = 0',
      '    i = 0',
      '    while i < 3:',
      '        s = s + int(x) + ord(ch) + bool(x)',
      '        i = i + 1',
      '    return s',
      'print(work(2, "a"))',
    ].join('\n'),
  },
  {
    name: 'str_mul_local',
    // 尾部 x = a*k; return x：乘法对象结果经局部续用；B 编译，A 回落。
    expect: 'run',
    source: [
      'def repeat(n, a, k):',
      '    i = 0',
      '    while i < n:',
      '        i = i + 1',
      '    result = a * k',
      '    return result',
      'print(repeat(2, "ab", 3))',
    ].join('\n'),
  },
  {
    name: 'method_len',
    // len(obj.m())：方法结果只取长度、结果对象释放；B 编译，A 回落。
    expect: 'run',
    source: [
      'class Box:',
      '    def text(self):',
      '        return "abcd"',
      'def run(n, box):',
      '    i = 0',
      '    while i < n:',
      '        i = i + 1',
      '    return len(box.text())',
      'print(run(2, Box()))',
    ].join('\n'),
  },
  {
    name: 'len_mul',
    // len(a*b) 长度快路：不分配对象；B 编译，A 回落。
    expect: 'run',
    source: [
      'def total(n, a, k):',
      '    i = 0',
      '    while i < n:',
      '        i = i + 1',
      '    return len(a * k)',
      'print(total(2, "ab", 3))',
    ].join('\n'),
  },
  {
    name: 'len_add',
    // len(a+b) 长度快路：不分配对象，直接算长度和；B 编译，A 回落。
    expect: 'run',
    source: [
      'def total(n, a, b):',
      '    i = 0',
      '    while i < n:',
      '        i = i + 1',
      '    return len(a + b)',
      'print(total(2, "ab", "cd"))',
    ].join('\n'),
  },
  {
    name: 'str_mul',
    // 尾部 str * int（新对象结果）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def repeat(n, a, k):',
      '    i = 0',
      '    while i < n:',
      '        i = i + 1',
      '    return a * k',
      'print(repeat(2, "ab", 3))',
    ].join('\n'),
  },
  {
    name: 'str_add_local',
    // 尾部 x = a+b; return x：对象结果经局部续用；B 编译，A 回落。
    expect: 'run',
    source: [
      'def concat(n, a, b):',
      '    i = 0',
      '    while i < n:',
      '        i = i + 1',
      '    result = a + b',
      '    return result',
      'print(concat(2, "ab", "cd"))',
    ].join('\n'),
  },
  {
    name: 'list_add',
    // 尾部 list + list（新对象结果）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def merge(n, a, b):',
      '    i = 0',
      '    while i < n:',
      '        i = i + 1',
      '    return a + b',
      'print(merge(2, [1], [2]))',
    ].join('\n'),
  },
  {
    name: 'str_add',
    // 尾部 str + str（新对象结果）；int + int 仍走整数快路。B 编译，A 回落。
    expect: 'run',
    source: [
      'def concat(n, a, b):',
      '    i = 0',
      '    while i < n:',
      '        i = i + 1',
      '    return a + b',
      'print(concat(2, "ab", "cd"))',
    ].join('\n'),
  },
  {
    name: 'list_order',
    // 精确 list/tuple 的字典序 <；B 编译，A 回落。
    expect: 'run',
    source: [
      'def count(values, target):',
      '    s = 0',
      '    for x in values:',
      '        if x < target:',
      '            s = s + 1',
      '    return s',
      'print(count([[1], [2], [1, 2]], [1, 2]))',
    ].join('\n'),
  },
  {
    name: 'str_order',
    // 精确 str 的 <（字典序）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def count(values, target):',
      '    s = 0',
      '    for x in values:',
      '        if x < target:',
      '            s = s + 1',
      '    return s',
      'print(count(["a", "bb", "c"], "bb"))',
    ].join('\n'),
  },
  {
    name: 'container_eq',
    // 精确 list/tuple 的 ==（递归、不跑用户 __eq__）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def count(values, target):',
      '    s = 0',
      '    for x in values:',
      '        if x == target:',
      '            s = s + 1',
      '    return s',
      'print(count([[1, 2], [3], [1, 2]], [1, 2]))',
    ].join('\n'),
  },
  {
    name: 'str_eq',
    // 精确 str 的 ==（对象比较 helper，int/str 混合 false）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def count(values, target):',
      '    s = 0',
      '    for x in values:',
      '        if x == target:',
      '            s = s + 1',
      '    return s',
      'print(count(["a", "b", "a"], "a"))',
    ].join('\n'),
  },
  {
    name: 'method_general',
    // 用户类实例方法 tail 调用：core 绑定 method+self；B 编译，A 回落。
    expect: 'run',
    source: [
      'class Box:',
      '    def get(self):',
      '        return 7',
      'def run(n, box):',
      '    i = 0',
      '    while i < n:',
      '        i = i + 1',
      '    return box.get()',
      'print(run(3, Box()))',
    ].join('\n'),
  },
  {
    name: 'int_methods',
    // 精确 int 的 bit_length()/bit_count() 方法调用（纯 int 结果）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def work(n):',
      '    s = 0',
      '    i = 0',
      '    while i < n:',
      '        s = s + i.bit_length() + i.bit_count()',
      '        i = i + 1',
      '    return s',
      'print(work(6))',
    ].join('\n'),
  },
  {
    name: 'sum_bool',
    // sum 容器的 bool 元素按 1/0 求和（bool 是 int）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def total(values):',
      '    s = 0',
      '    i = 0',
      '    while i < 2:',
      '        s = s + sum(values)',
      '        i = i + 1',
      '    return s',
      'print(total([True, False, True]))',
    ].join('\n'),
  },
  {
    name: 'sum_start',
    // 纯内建 sum(容器, start)；B 编译，A 回落。
    expect: 'run',
    source: [
      'def total(values):',
      '    s = 0',
      '    i = 0',
      '    while i < 2:',
      '        s = s + sum(values, 10)',
      '        i = i + 1',
      '    return s',
      'print(total([1, 2, 3]))',
    ].join('\n'),
  },
  {
    name: 'sum',
    // 纯内建 sum(容器)（精确 int 元素，溢出回落）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def total(values):',
      '    s = 0',
      '    i = 0',
      '    while i < 2:',
      '        s = s + sum(values)',
      '        i = i + 1',
      '    return s',
      'print(total([1, 2, 3]))',
    ].join('\n'),
  },
  {
    name: 'dict_int',
    // dict 精确 int 键的读/写（写缓冲提交）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def f(d, n):',
      '    s = 0',
      '    i = 0',
      '    while i < n:',
      '        d[1] = d[1] + 1',
      '        s = s + d[1]',
      '        i = i + 1',
      '    return s',
      'print(f({1: 10, 2: 20}, 3))',
    ].join('\n'),
  },
  {
    name: 'pow3',
    // 纯内建 pow(a,b,m)（模幂，int 结果；b<0/m<=0 回落）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def work(n):',
      '    s = 0',
      '    i = 0',
      '    while i < n:',
      '        s = s + pow(2, i, 1000)',
      '        i = i + 1',
      '    return s',
      'print(work(5))',
    ].join('\n'),
  },
  {
    name: 'pow',
    // 纯内建 pow(2, i)（int 结果，溢出/负指数回落）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def work(n):',
      '    s = 0',
      '    i = 0',
      '    while i < n:',
      '        s = s + pow(2, i)',
      '        i = i + 1',
      '    return s',
      'print(work(5))',
    ].join('\n'),
  },
  {
    name: 'for_object_len',
    // 非 int 元素（dict 字符串键/列表字符串）用 len(x) 只读消费；B 编译，A 回落。
    expect: 'run',
    source: [
      'def total(values):',
      '    s = 0',
      '    for x in values:',
      '        s = s + len(x)',
      '    return s',
      'print(total({"a": 1, "bb": 2}))',
    ].join('\n'),
  },
  {
    name: 'for_dict_set',
    // for x in dict（int 键）/set/frozenset（int 元素）：iter_at helper；B 编译，A 回落。
    expect: 'run',
    source: [
      'def total(values):',
      '    s = 0',
      '    for x in values:',
      '        s = s + x',
      '    return s',
      'print(total({1: 10, 2: 20, 3: 30}))',
    ].join('\n'),
  },
  {
    name: 'for_range_obj',
    // `for x in range_object`：核心 length_of/sequence_int_at 支持 range；B 编译，A 回落。
    expect: 'run',
    source: [
      'def total(values):',
      '    s = 0',
      '    for x in values:',
      '        s = s + x',
      '    return s',
      'print(total(range(4)))',
    ].join('\n'),
  },
  {
    name: 'for_each',
    // `for x in values`（精确 list/tuple）改写成隐藏下标 while；B 编译，A 回落。
    expect: 'run',
    source: [
      'def total(values):',
      '    s = 0',
      '    for x in values:',
      '        s = s + x',
      '    return s',
      'print(total([10, 20, 30]))',
    ].join('\n'),
  },
  {
    name: 'minmax',
    // 纯内建 min/max 双参；B 编译，A 回落。
    expect: 'run',
    source: [
      'def work(n):',
      '    s = 0',
      '    i = 0',
      '    while i < n:',
      '        s = s + min(i, 3) + max(i, 5)',
      '        i = i + 1',
      '    return s',
      'print(work(6))',
    ].join('\n'),
  },
  {
    name: 'range_break',
    // `if cond: break` 的迭代器清理 POP_TOP 换成跳出口；B 编译，A 回落。
    expect: 'run',
    source: [
      'def sum_break(n):',
      '    s = 0',
      '    for i in range(n):',
      '        if i == 2:',
      '            break',
      '        s = s + i',
      '    return s',
      'print(sum_break(6))',
    ].join('\n'),
  },
  {
    name: 'range_step_var',
    // step 为参数（运行时符号分支）；0 回落解释器抛 ValueError。
    expect: 'run',
    source: [
      'def run(start, stop, step):',
      '    s = 0',
      '    for i in range(start, stop, step):',
      '        s = s + i',
      '    return s',
      'print(run(5, 1, -1))',
      'print(run(1, 10, 2))',
      'try:',
      '    run(1, 5, 0)',
      'except ValueError:',
      '    print("ValueError")',
    ].join('\n'),
  },
  {
    name: 'range_neg_step',
    // `range(start, stop, -1)` 常量负 step；B 编译，A 回落。
    expect: 'run',
    source: [
      'def down(start, stop):',
      '    s = 0',
      '    for i in range(start, stop, -1):',
      '        s = s + i',
      '    return s',
      'print(down(5, 1))',
    ].join('\n'),
  },
  {
    name: 'range_step',
    // `range(start, stop, 2)` 常量正 step；B 编译，A 回落。
    expect: 'run',
    source: [
      'def sumstep(start, stop):',
      '    s = 0',
      '    for i in range(start, stop, 2):',
      '        s = s + i',
      '    return s',
      'print(sumstep(1, 10))',
    ].join('\n'),
  },
  {
    name: 'range_2arg',
    // `range(a, b)` 两参数；B 编译，A 回落。
    expect: 'run',
    source: [
      'def sumrange(a, b):',
      '    s = 0',
      '    for i in range(a, b):',
      '        s = s + i',
      '    return s',
      'print(sumrange(3, 7))',
    ].join('\n'),
  },
  {
    name: 'range_if',
    // range body 带 if（前向跳转重映射）；B 编译，A 回落。
    expect: 'run',
    source: [
      'def sum_if(n):',
      '    s = 0',
      '    for i in range(n):',
      '        if i > 2:',
      '            s = s + i',
      '    return s',
      'print(sum_if(6))',
    ].join('\n'),
  },
  {
    name: 'range_loop',
    // `for i in range(n)` 改写成 while；B 编译，A 回落。
    expect: 'run',
    source: [
      'def sumrange(n):',
      '    s = 0',
      '    for i in range(n):',
      '        s = s + i',
      '    return s',
      'print(sumrange(10))',
    ].join('\n'),
  },
  {
    name: 'len_loop',
    // 纯内建 len 调用 + list 下标；B 编译，A 回落。
    expect: 'run',
    source: [
      'def total(values):',
      '    n = len(values)',
      '    i = 0',
      '    s = 0',
      '    while i < n:',
      '        s = s + values[i]',
      '        i = i + 1',
      '    return s',
      'print(total([10, 20, 30]))',
    ].join('\n'),
  },
  {
    name: 'dict_subscr',
    // 精确 dict 的 str 键 + int 值；B 编译，A 回落。
    expect: 'run',
    source: [
      'def get(data, key):',
      '    n = 1',
      '    while n > 0:',
      '        n = n - 1',
      '    return data[key]',
      'print(get({"a": 1, "b": 2}, "b"))',
      'print(get({"a": 1, "b": 2}, "a"))',
    ].join('\n'),
  },
  {
    name: 'store_subscr',
    // list 下标写缓冲：帧成功才提交；B 编译，A 回落。
    expect: 'run',
    source: [
      'def setitem(values, index, value):',
      '    n = 1',
      '    while n > 0:',
      '        n = n - 1',
      '    values[index] = value',
      '    return values[index]',
      'data = [1, 2, 3]',
      'print(setitem(data, 1, 9))',
      'print(data)',
    ].join('\n'),
  },
  {
    name: 'subscript',
    // 只读 list/tuple 的精确 int 下标；B 编译，A 回落。
    expect: 'run',
    source: [
      'def get(values, index):',
      '    n = 1',
      '    while n > 0:',
      '        n = n - 1',
      '    return values[index]',
      'print(get([10, 20, 30], 1))',
    ].join('\n'),
  },
  {
    name: 'call_tail',
    // 尾调用：`apply` 先跑循环，最后 `return f(x)`；B 编译，A 回落。
    expect: 'run',
    source: [
      'def twice(x):',
      '    return x + x',
      'def apply(f, x):',
      '    n = 1',
      '    while n > 0:',
      '        n = n - 1',
      '    return f(x)',
      'print(apply(twice, 21))',
    ].join('\n'),
  },
  {
    name: 'calls_not_compiled',
    // 模块帧含 `CALL` ⇒ 谓词拦下；结果照常由解释器算。
    expect: 'none',
    source: ['def add(a, b):', '    return a + b', 'print(add(20, 22))'].join('\n'),
  },
  {
    name: 'region_loop',
    // 整帧因 tuple 常量被拒；循环区域应被第二层 JIT 接管。
    expect: 'run',
    source: [
      'def f(n):',
      '    x = len((1, 2, 3))',
      '    s = 0',
      '    i = 0',
      '    while i < n:',
      '        s = s + i',
      '        i = i + 1',
      '    return s + x',
      'print(f(1000))',
    ].join('\n'),
  },

  {
    name: 'region_range',
    // 整帧因 tuple 常量被拒；range 循环区域（无 FOR_ITER）接管。
    expect: 'run',
    source: [
      'def f(n):',
      '    x = len((1, 2, 3))',
      '    s = 0',
      '    for i in range(n):',
      '        s = s + i',
      '    return s',
      'print(f(1000))',
    ].join('\n'),
  },

  {
    name: 'region_range23',
    // range(start, stop) / range(start, stop, step)；整帧因 tuple 常量被拒。
    expect: 'run',
    source: [
      'def f(n):',
      '    x = len((1, 2, 3))',
      '    s = 0',
      '    for i in range(10, n):',
      '        s = s + i',
      '    return s',
      'def g(n):',
      '    x = len((1, 2, 3))',
      '    s = 0',
      '    for i in range(10, n, 2):',
      '        s = s + i',
      '    return s',
      'print(f(1000))',
      'print(g(1000))',
    ].join('\n'),
  },

  {
    name: 'tail_recursion',
    recursion: true,
    // 无回边的自尾递归：整帧 JIT 编译，调用桥保留 Python 帧（不做 TCO）。
    expect: 'run',
    source: [
      'def fib_tail(n, a, b):',
      '    if n == 0:',
      '        return a',
      '    return fib_tail(n - 1, b, a + b)',
      'print(fib_tail(10, 0, 1))',
    ].join('\n'),
  },

  {
    name: 'fact_value',
    recursion: true,
    // 纯帧非尾递归：fact(n-1) 结果参与乘法；int 结果压回 JIT 值栈。
    expect: 'run',
    source: [
      'def fact(n):',
      '    if n <= 1:',
      '        return 1',
      '    return n * fact(n - 1)',
      'print(fact(10))',
    ].join('\n'),
  },

  {
    name: 'object_pick',
    recursion: true,
    // 非尾自递归对象结果经局部分配再返回；JIT 值栈与返回值接管对象所有权。
    expect: 'run',
    source: [
      'def pick(n, x):',
      '    if n == 0:',
      '        return x',
      '    y = pick(n - 1, x)',
      '    z = 0',
      '    return y',
      'print(pick(10, "abc"))',
    ].join('\n'),
  },

  {
    name: 'fact_big',
    recursion: true,
    // 递归对象结果：大整数乘法走对象算术；逐帧 current_function 让自调用不回落。
    expect: 'run',
    source: [
      'def fact(n):',
      '    if n <= 1:',
      '        return 1',
      '    return n * fact(n - 1)',
      'print(fact(21))',
    ].join('\n'),
  },

];

/** 占位 import：这些脚本不碰 fs／net，只用到 clock 的空实现与常量槽位。 */
function hostStubs() {
  return {
    pa_host_slot_call: () => 6,
    clock_now_ns: () => 0n,
    clock_monotonic_ns: () => 0n,
    clock_sleep_ns: () => {},
  };
}

/**
 * 建一个独立实例跑一段源码。
 *
 * `withJit` 为真时显式调 `pyawa_wasm_jit_install`（wasm 上读不到环境变量，默认关）；
 * `interruptBefore` 为真时在 `exec` 之前置实例级中断，验证 JIT 仍如实交回解释器。
 * 每次调用都新建 `createJit`：token 是每实例分配的，跨实例复用会串号。
 */
function runProgram(module, program, options) {
  const settings = options || {};
  // `createJit` 需要 wasm.memory，但 import 又要在实例化时给出 ⇒ 先用可后填的宿主对象。
  const host = { memory: null };
  const jit = createJit(host);
  const stdout = [];
  const stderr = [];
  const imports = {
    pyawa_host: Object.assign(hostStubs(), jit.imports, {
      fs_write: (handle, pointer, length) => {
        const text = Buffer.from(
          new Uint8Array(host.memory.buffer).slice(pointer, pointer + length)
        );
        if (handle === 2) stderr.push(text);
        else stdout.push(text);
        return 0;
      },
    }),
  };
  const wasm = new WebAssembly.Instance(module, imports).exports;
  host.memory = wasm.memory;
  host.exports = wasm;

  const bytes = () => new Uint8Array(host.memory.buffer);
  const view = () => new DataView(host.memory.buffer);
  const cstr = (text) => {
    const raw = Buffer.from(text, 'utf8');
    const handle = { ptr: wasm.pyawa_wasm_alloc(raw.length + 1), len: raw.length + 1 };
    bytes().set(raw, handle.ptr);
    bytes()[handle.ptr + raw.length] = 0;
    return handle;
  };
  const errorMessage = (state) => {
    const pointer = wasm.pa_errmsg(state);
    if (!pointer) return '';
    const memory = bytes();
    let end = pointer;
    while (memory[end] !== 0) end += 1;
    return Buffer.from(memory.slice(pointer, end)).toString('utf8');
  };

  const state = wasm.paL_newstate();
  if (!state) fail(`${program.name}: paL_newstate 返回 NULL`);
  if (settings.interruptBefore) {
    if ((wasm.pa_interrupt(state) | 0) !== PA_OK) fail(`${program.name}: pa_interrupt 失败`);
  }
  if (settings.clearBefore) {
    const cleared = wasm.pa_clear_interrupt(state) | 0;
    if (cleared !== PA_OK) fail(`${program.name}: pa_clear_interrupt => ${cleared}`);
  }
  if (settings.withJit) {
    const code = wasm.pyawa_wasm_jit_install(state) | 0;
    if (code !== PA_OK) fail(`${program.name}: pyawa_wasm_jit_install => ${code}`);
  }
  if (settings.recursion) {
    if (typeof wasm.pyawa_wasm_jit_set_recursion !== 'function') {
      fail(`${program.name}: 宿主缺少 pyawa_wasm_jit_set_recursion`);
    }
    const code = wasm.pyawa_wasm_jit_set_recursion(state, 1) | 0;
    if (code !== PA_OK) fail(`${program.name}: pyawa_wasm_jit_set_recursion => ${code}`);
  }

  const sourceHandle = cstr(program.source);
  const chunkHandle = cstr('<e10>');
  const modeHandle = cstr('python');
  const started = process.hrtime.bigint();
  const rc =
    wasm.pa_exec_string(state, sourceHandle.ptr, -1, chunkHandle.ptr, modeHandle.ptr, 0) | 0;
  const elapsedMs = Number(process.hrtime.bigint() - started) / 1e6;
  const message = errorMessage(state);
  wasm.pyawa_wasm_free(sourceHandle.ptr, sourceHandle.len);
  wasm.pyawa_wasm_free(chunkHandle.ptr, chunkHandle.len);
  wasm.pyawa_wasm_free(modeHandle.ptr, modeHandle.len);
  wasm.pa_destroy(state);

  return {
    rc,
    message,
    stdout: Buffer.concat(stdout).toString('utf8'),
    stderr: Buffer.concat(stderr).toString('utf8'),
    elapsedMs,
    stats: jit.stats,
  };
}

/** 两次运行的**可观测量**必须逐字节相同（`G1`）。 */
function sameObservation(off, on) {
  return (
    off.rc === on.rc &&
    off.message === on.message &&
    off.stdout === on.stdout &&
    off.stderr === on.stderr
  );
}

function describe(run) {
  return `rc=${run.rc} msg=${JSON.stringify(run.message)} stdout=${JSON.stringify(
    run.stdout
  )} stderr=${JSON.stringify(run.stderr)}`;
}

function main() {
  const wasmPath =
    process.argv[2] ||
    path.join(
      __dirname,
      '..',
      '..',
      'target',
      'wasm32-unknown-unknown',
      'release',
      'pyawa_runtime.wasm'
    );
  if (!fs.existsSync(wasmPath)) fail(`找不到 wasm 产物：${wasmPath}`);
  const module = new WebAssembly.Module(fs.readFileSync(wasmPath));

  for (const program of PROGRAMS) {
    const off = runProgram(module, program, { withJit: false });
    const on = runProgram(module, program, { withJit: true, recursion: !!program.recursion });
    if (!sameObservation(off, on)) {
      fail(
        `${program.name}: JIT 关／开结果不同\n  关：${describe(off)}\n  开：${describe(on)}`
      );
    }
    if (program.expect === 'run') {
      if (on.stats.compiled < 1) fail(`${program.name}: 一份函数都没编译（predicate 或 host 挂了）`);
      if (on.stats.compiledRuns < 1) {
        fail(`${program.name}: 没有一帧由 JS 函数跑完（compiledRuns=${on.stats.compiledRuns}）`);
      }
    } else if (program.expect === 'fallback') {
      if (on.stats.compiled < 1) fail(`${program.name}: 一份函数都没编译`);
      if (on.stats.compiledRuns !== 0) {
        fail(`${program.name}: 守卫应让每一帧都回落（compiledRuns=${on.stats.compiledRuns}）`);
      }
      if (on.stats.fallbacks < 1) fail(`${program.name}: 没有发生回落（守卫没生效？）`);
    } else if (on.stats.compiled !== 0) {
      fail(`${program.name}: 含调用／容器的帧不该编译（compiled=${on.stats.compiled}）`);
    }
    console.log(
      `E10 PASS: ${program.name}（compiled=${on.stats.compiled}、runs=${on.stats.runs}、` +
        `compiledRuns=${on.stats.compiledRuns}、fallbacks=${on.stats.fallbacks}）`
    );
  }

  // 小循环/溢出对象路径按收益门回落；仍要求输出与关态一致。
  const overflowOff = runProgram(module, PROGRAMS[3], { withJit: false });
  const overflowOn = runProgram(module, PROGRAMS[3], { withJit: true });
  if (overflowOff.stdout.trim() !== '9223372036854775808') {
    fail(`overflow_multiply: 2^63 的结果不对（${overflowOff.stdout.trim()}）`);
  }
  if (overflowOn.stats.compiledRuns !== 0) {
    fail(`overflow_multiply: 小循环/溢出不应整帧执行（compiledRuns=${overflowOn.stats.compiledRuns}）`);
  }
  console.log('E10 PASS: 小循环/溢出按收益门回落，结果与关态相同');

  // 中断：置位后两条路都必须抛同一个错误（JIT 在进帧时看到中断就交回解释器）。
  const interruptProgram = PROGRAMS[0];
  const interruptOff = runProgram(module, interruptProgram, {
    withJit: false,
    interruptBefore: true,
  });
  const interruptOn = runProgram(module, interruptProgram, {
    withJit: true,
    interruptBefore: true,
  });
  if (interruptOff.rc === PA_OK) fail('中断用例：关态竟然跑成功了');
  if (!sameObservation(interruptOff, interruptOn)) {
    fail(
      `中断用例：关／开结果不同\n  关：${describe(interruptOff)}\n  开：${describe(interruptOn)}`
    );
  }
  // 反证：同一个源、同样的 JIT 开关，只要把中断清掉就应当正常跑完（否则「失败」另有原因）。
  const clearedOff = runProgram(module, interruptProgram, {
    withJit: false,
    interruptBefore: true,
    clearBefore: true,
  });
  const clearedOn = runProgram(module, interruptProgram, {
    withJit: true,
    interruptBefore: true,
    clearBefore: true,
  });
  if (clearedOff.rc !== PA_OK || clearedOn.rc !== PA_OK) {
    fail(`中断反证：清掉中断后仍失败（关 ${clearedOff.rc}／开 ${clearedOn.rc}）`);
  }
  if (clearedOn.stdout !== clearedOff.stdout) {
    fail('中断反证：清掉中断后关／开输出不同');
  }
  console.log(
    `E10 PASS: 中断（rc=${interruptOn.rc}、message=${JSON.stringify(interruptOn.message)}；` +
      '清掉中断后两档都跑完）'
  );

  if (optimizeCalls === 0) {
    fail('P2 优化 hook 没有被调用');
  }
  console.log(
    `E10 PASS: P2 优化 hook（调用 ${optimizeCalls} 次，优化 ${optimizeMs.toFixed(1)} ms）`
  );

  // 性能门：整帧整数循环，JIT 每轮耗时 ≤ 解释器 1/3。
  const bench = {
    name: 'bench_loop',
    source: [
      'def loop(n):',
      '    total = 0',
      '    i = 0',
      '    while i < n:',
      '        total = total + i',
      '        i = i + 1',
      '    return total',
      'print(loop(300000))',
    ].join('\n'),
  };
  // 各跑三轮取中位（编译开销只落在开态第一轮里，取中位可把它摊掉）。
  const rounds = 3;
  const offTimes = [];
  const onTimes = [];
  for (let round = 0; round < rounds; round += 1) {
    offTimes.push(runProgram(module, bench, { withJit: false }).elapsedMs);
    onTimes.push(runProgram(module, bench, { withJit: true }).elapsedMs);
  }
  const median = (values) => values.slice().sort((a, b) => a - b)[Math.floor(values.length / 2)];
  const offMs = median(offTimes);
  const onMs = median(onTimes);
  const iterations = 300000;
  const offNs = (offMs * 1e6) / iterations;
  const onNs = (onMs * 1e6) / iterations;
  if (!(onNs * 3 <= offNs)) {
    fail(
      `性能门未过：解释器 ${offNs.toFixed(1)} ns/轮、JIT ${onNs.toFixed(1)} ns/轮（要求 JIT ≤ 1/3）`
    );
  }
  console.log(
    `E10 PASS: 性能门（解释器 ${offNs.toFixed(1)} → JIT ${onNs.toFixed(1)} ns/轮，` +
      `加速 ${(offNs / onNs).toFixed(1)}×）`
  );

  process.exit(0);
}

if (process.env.PYAWA_BINARYEN === '1') {
  import('binaryen')
    .then((loaded) => {
      installBinaryenHook(loaded.default);
      main();
    })
    .catch((error) => {
      console.error(`E10 FAIL: 加载 binaryen 失败: ${error && error.message}`);
      process.exit(1);
    });
} else {
  main();
}
