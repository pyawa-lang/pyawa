// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
// **pyawa wasm 的 JS JIT 宿主库**（`docs/DESIGN-JIT.md` §11，A 方案）。
//
// 用法（Node／浏览器／WebKit／ArkWeb 通用，ES5、零依赖、单文件）：
//
//   var jit = require('./pyawa-jit.js').createJit(wasm);   // wasm = Instance.exports
//   var instance = new WebAssembly.Instance(module, {
//     pyawa_host: Object.assign({
//       pa_host_slot_call: function () { return 6; },
//       clock_now_ns: function () { return 0n; },
//       clock_monotonic_ns: function () { return 0n; },
//       clock_sleep_ns: function () {},
//       fs_write: function () { return 0; }
//     }, jit.imports),
//   });
//   ...
//   wasm.pyawa_wasm_jit_install(state);   // 显式打开 JIT（默认关）
//
// 契约（与 `crates/pyawa-jit/src/js_backend.rs` 一一对应）：
//
// - `pa_host_jit_compile(token, src_ptr, src_len, nlocals)`：把一段**纯 ASCII** JS 源码
//   （源码本身就是 `function (S,L,K,out) {...}` 表达式）编译成函数。返回 `0` 接受；
//   非 `0` 拒绝（CSP 无 `unsafe-eval`、引擎不支持 `new Function`、源码有语法错）。
// - `pa_host_jit_run(token, locals_ptr, kinds_ptr, out_ptr)`：按 token 派发。`locals` 是
//   `Float64Array`、`kinds` 是 `Uint8Array`、`out` 是长度 1 的 `Float64Array`，三者都是
//   **wasm 线性内存的视图**（不拷贝）。返回标签：`0` 回落／`1` int／`2` bool。
//
// 两条硬约束：
//
// 1. **每次调用都重建视图**：wasm 内存增长会让旧的 `ArrayBuffer` 变 detached，缓存视图会在
//    一次扩容后全线报错。
// 2. **生成的函数不得把异常穿回 wasm**：wasm32 是 `panic=abort`，异常跨边界即 trap ⇒ 这里
//    统一 `try/catch`，异常一律按「回落」处理并停用 JIT（避免每帧重抛）。

'use strict';

/** 安全整数判定（`2^53 - 1` 以内；与生成代码里的 `S(...)` 守卫同一口径）。 */
var isSafeInteger =
  typeof Number.isSafeInteger === 'function'
    ? Number.isSafeInteger
    : function (value) {
        return (
          typeof value === 'number' &&
          isFinite(value) &&
          Math.floor(value) === value &&
          Math.abs(value) <= 9007199254740991
        );
      };

/**
 * 建一个 JIT 宿主，绑定到某个已实例化的 wasm。
 *
 * `wasm` 是 `WebAssembly.Instance#exports`（用于取 `memory`）。
 * 返回 `{ imports, stats }`：`imports` 合进 `pyawa_host`；`stats` 是只读计数（调试用）。
 */
function createJit(wasm) {
  // token → { fn, nlocals }：`pa_host_jit_compile` 成功后登记，`pa_host_jit_run` 查表。
  var table = {};
  // 宿主侧总开关：一旦编译器拒绝或生成函数抛异常，就不再尝试（避免每帧重复失败）。
  var unavailable = false;
  var stats = {
    compiled: 0, // 成功编译的函数数
    optimized: 0, // 经过可选 wasm 优化 hook 的模块数
    optimizeErrors: 0, // 优化 hook 抛错的次数（抛错时退回未优化字节）
    refused: 0, // 被拒绝的编译请求数
    runs: 0, // 进入 JS 函数的帧数
    compiledRuns: 0, // JS 函数跑完整帧的次数
    fallbacks: 0, // JS 函数放弃（返回 0）的次数
    threw: 0, // 生成函数抛异常的次数（应恒 0）
    lastError: '', // 最近一次编译/执行错误（诊断用）
  };

  /** 当前 wasm 内存的字节视图（**每次重建**，防 detached）。 */
  function bytes() {
    return new Uint8Array(wasm.memory.buffer);
  }

  /**
   * 把 wasm 线性内存里的一段字节按 **latin1** 解成字符串。
   *
   * 生成代码是纯 ASCII，所以一字节一字符；不用 `TextDecoder`（WebKit／ArkWeb 上的可用性
   * 不必赌，latin1 手写循环在 2 KB 级别的源码上开销可忽略）。
   */
  function decodeLatin1(ptr, len) {
    var raw = bytes();
    var out = '';
    var chunk = [];
    for (var index = 0; index < len; index += 1) {
      chunk.push(raw[ptr + index]);
      if (chunk.length === 4096) {
        out += String.fromCharCode.apply(null, chunk);
        chunk = [];
      }
    }
    if (chunk.length > 0) {
      out += String.fromCharCode.apply(null, chunk);
    }
    return out;
  }

  return {
    imports: {
      /** 编译一份源码：成功返回 0；拒绝返回 -1（此后该实例不再尝试编译）。 */
      pa_host_jit_compile: function (token, srcPointer, srcLength, nlocals) {
        if (unavailable) {
          stats.refused += 1;
          return -1;
        }
        try {
          var raw = new Uint8Array(wasm.memory.buffer, srcPointer, srcLength);
          // **B 案**：生成物是 wasm 模块（`\0asm` 魔数）。模块导入解释器自己的线性内存，
          // 导出 `run(locals_ptr: i32, kinds_ptr: i32, out_ptr: i32) -> i32`。
          if (raw.length >= 4 && raw[0] === 0x00 && raw[1] === 0x61 &&
              raw[2] === 0x73 && raw[3] === 0x6d) {
            // P2：可选 wasm 优化 hook（例如 Binaryen.js）。默认不启用；hook 抛错时
            // 退回未优化字节，保证 JIT 编译不被外部优化器拖垮。
            var optimize = typeof globalThis !== 'undefined'
              ? globalThis.PyawaJitOptimizeWasm
              : undefined;
            if (typeof optimize === 'function') {
              try {
                var optimized = optimize(raw);
                if (optimized && optimized.length >= 4) {
                  raw = optimized;
                  stats.optimized += 1;
                }
              } catch (error) {
                stats.optimizeErrors += 1;
              }
            }
            var module = new WebAssembly.Module(raw);
            var imports = { env: { memory: wasm.memory } };
            var exports = wasm.exports || wasm;
            if (typeof exports.pyawa_wasm_jit_load_attr === 'function') {
              imports.env.pyawa_wasm_jit_load_attr = exports.pyawa_wasm_jit_load_attr;
            }
            if (typeof exports.pyawa_wasm_jit_store_attr === 'function') {
              imports.env.pyawa_wasm_jit_store_attr = exports.pyawa_wasm_jit_store_attr;
            }
            if (typeof exports.pyawa_wasm_jit_call_tail === 'function') {
              imports.env.pyawa_wasm_jit_call_tail = exports.pyawa_wasm_jit_call_tail;
            }
            if (typeof exports.pyawa_wasm_jit_subscr === 'function') {
              imports.env.pyawa_wasm_jit_subscr = exports.pyawa_wasm_jit_subscr;
            }
            if (typeof exports.pyawa_wasm_jit_iter === 'function') {
              imports.env.pyawa_wasm_jit_iter = exports.pyawa_wasm_jit_iter;
            }
            if (typeof exports.pyawa_wasm_jit_call_method === 'function') {
              imports.env.pyawa_wasm_jit_call_method = exports.pyawa_wasm_jit_call_method;
            }
            if (typeof exports.pyawa_wasm_jit_call_value === 'function') {
              imports.env.pyawa_wasm_jit_call_value = exports.pyawa_wasm_jit_call_value;
            }
            if (typeof exports.pyawa_wasm_jit_return_object === 'function') {
              imports.env.pyawa_wasm_jit_return_object = exports.pyawa_wasm_jit_return_object;
            }
            if (typeof exports.pyawa_wasm_jit_call_method_len === 'function') {
              imports.env.pyawa_wasm_jit_call_method_len = exports.pyawa_wasm_jit_call_method_len;
            }
            if (typeof exports.pyawa_wasm_jit_store_subscr === 'function') {
              imports.env.pyawa_wasm_jit_store_subscr = exports.pyawa_wasm_jit_store_subscr;
            }
            if (typeof exports.pyawa_wasm_jit_intrinsic === 'function') {
              imports.env.pyawa_wasm_jit_intrinsic = exports.pyawa_wasm_jit_intrinsic;
            }
            var instance = new WebAssembly.Instance(module, imports);
            table[token] = { kind: 'wasm', instance: instance, nlocals: nlocals | 0 };
            stats.compiled += 1;
            return 0;
          }
          // **A 案**：JS 源码，交给 `new Function`。
          var source = decodeLatin1(srcPointer, srcLength);
          // 源码是 `function (S,L,K,out) {...}` 表达式：包进工厂函数再取出来。
          var factory = new Function('"use strict";return (' + source + '\n);');
          var fn = factory();
          table[token] = { kind: 'js', fn: fn, nlocals: nlocals | 0 };
          stats.compiled += 1;
          return 0;
        } catch (error) {
          unavailable = true;
          stats.lastError = String(error && error.message ? error.message : error);
          stats.refused += 1;
          return -1;
        }
      },

      /** 跑一帧：返回标签（0 回落／1 int／2 bool），载荷写 `out[0]`。 */
      pa_host_jit_run: function (token, localsPointer, kindsPointer, outPointer, globalsPointer,
                                 statePointer, codePointer) {
        var entry = table[token];
        if (entry === undefined) {
          return 0;
        }
        stats.runs += 1;
        var tag;
        try {
          if (entry.kind === 'wasm') {
            // B 案：wasm 模块自己按指针读写线性内存；宿主只传指针。
            tag = entry.instance.exports.run(
              localsPointer, kindsPointer, outPointer, globalsPointer, statePointer, codePointer) | 0;
          } else {
            var buffer = wasm.memory.buffer;
            var locals = new Float64Array(buffer, localsPointer, entry.nlocals);
            var kinds = new Uint8Array(buffer, kindsPointer, entry.nlocals);
            var out = new Float64Array(buffer, outPointer, 1);
            tag = entry.fn(isSafeInteger, locals, kinds, out);
          }
        } catch (error) {
          // 生成函数理论上不抛（越界都是 `return 0`）；真抛了就按回落处理并停用。
          unavailable = true;
          stats.threw += 1;
          stats.lastError = String(error && error.message ? error.message : error);
          return 0;
        }
        if (tag === 1 || tag === 2 || tag === 3) {
          stats.compiledRuns += 1;
          return tag;
        }
        // 4 = 调用抛异常/延迟脚本调用；交给 wasm 解释器侧的错误处理，**不回落重跑**。
        if (tag === 4) {
          return tag;
        }
        stats.fallbacks += 1;
        return 0;
      },
    },
    stats: stats,
  };
}

if (typeof module !== 'undefined' && module.exports) {
  // Node：`require` 拿到的就是这份导出。不要再挂到 globalThis，以免污染验收进程。
  module.exports = { createJit: createJit, isSafeInteger: isSafeInteger };
} else if (typeof globalThis !== 'undefined') {
  // 浏览器经典脚本：宿主用 <script src="pyawa-jit.js"> 后直接调 createJit。
  globalThis.createJit = createJit;
  globalThis.isSafeInteger = isSafeInteger;
}
