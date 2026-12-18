// SPDX-FileCopyrightText: 2026 baitang-bt
// SPDX-License-Identifier: MIT OR Apache-2.0
// 官方浏览器宿主（docs/RELEASE.md「Web（浏览器，WASM）宿主」）。
//
// 只做三件事：按协议载入旁边的 pyawa_runtime.wasm、配上 pyawa_host 七条 import、
// 交出实例并跑一段纯计算。wasm 字节不在本文件里。
'use strict';

/** 0..999 的和。print 走 fs_write，页面上应出现 499500。 */
var SUM_SOURCE = [
  'def loop(n):',
  '    total = 0',
  '    i = 0',
  '    while i < n:',
  '        total = total + i',
  '        i = i + 1',
  '    return total',
  'print(loop(1000))',
].join('\n');

/** 本页不注册宿主函数：槽位回调返回 PA_ERR_INVALID（6）。 */
function slotCall() {
  return 6;
}

/** 挂钟纳秒：performance.timeOrigin + performance.now()，毫秒截成 BigInt 纳秒。 */
function clockNowNs() {
  var ms = performance.timeOrigin + performance.now();
  return BigInt(Math.trunc(ms * 1e6));
}

/** 单调钟纳秒：performance.now() 转 BigInt。起点任意，只要单调。 */
function clockMonotonicNs() {
  return BigInt(Math.trunc(performance.now() * 1e6));
}

/** 睡眠空操作。本页只做纯计算；单线程里真阻塞会冻住页面。 */
function clockSleepNs() {}

/**
 * 把 stdout／stderr（handle 1／2）解码进 #out。
 * 返回 0 表示整段写完；其它句柄返回非 0，VM 当机器错误。
 */
function fsWrite(holder, handle, ptr, len) {
  if (handle !== 1 && handle !== 2) {
    return 9;
  }
  if (!holder.memory) {
    return 9;
  }
  var bytes = new Uint8Array(holder.memory.buffer, ptr, len);
  document.getElementById('out').textContent += new TextDecoder('utf-8').decode(bytes);
  return 0;
}

/** 配 pyawa_host：时钟和标准流在本文件，JIT 两条只来自 createJit。 */
function makeImports(holder, jit) {
  return {
    pyawa_host: {
      pa_host_slot_call: slotCall,
      clock_now_ns: clockNowNs,
      clock_monotonic_ns: clockMonotonicNs,
      clock_sleep_ns: clockSleepNs,
      fs_write: function (handle, ptr, len) {
        return fsWrite(holder, handle, ptr, len);
      },
      pa_host_jit_compile: jit.imports.pa_host_jit_compile,
      pa_host_jit_run: jit.imports.pa_host_jit_run,
    },
  };
}

/** 把一段 JS 字符串放进 wasm 线性内存，末尾补 0。返回 {ptr, size}。 */
function allocCString(exports, text) {
  var raw = new TextEncoder().encode(text);
  var size = raw.length + 1;
  var ptr = exports.pyawa_wasm_alloc(size);
  if (!ptr) {
    throw new Error('pyawa_wasm_alloc 失败');
  }
  var mem = new Uint8Array(exports.memory.buffer);
  mem.set(raw, ptr);
  mem[ptr + raw.length] = 0;
  return { ptr: ptr, size: size };
}

/** 释放 allocCString 的缓冲区。 */
function freeCString(exports, handle) {
  exports.pyawa_wasm_free(handle.ptr, handle.size);
}

/** 读 wasm 内存里的 C 字符串（到第一个 0）。 */
function readCString(exports, ptr) {
  if (!ptr) {
    return '';
  }
  var mem = new Uint8Array(exports.memory.buffer);
  var end = ptr;
  while (mem[end] !== 0) {
    end += 1;
  }
  return new TextDecoder('utf-8').decode(mem.subarray(ptr, end));
}

/** 更新状态行。 */
function setStatus(text) {
  document.getElementById('status').textContent = text;
}

/**
 * 实例化之后：填上 memory、paL_newstate、可选装 JIT，再执行求和脚本。
 * JIT 安装失败时继续用解释器。
 */
function runSum(exports, holder) {
  holder.memory = exports.memory;
  var state = exports.paL_newstate();
  if (!state) {
    throw new Error('paL_newstate 返回 0');
  }
  var jitRc = exports.pyawa_wasm_jit_install(state) | 0;
  var source = allocCString(exports, SUM_SOURCE);
  var chunk = allocCString(exports, '<browser>');
  var mode = allocCString(exports, 'python');
  var rc = exports.pa_exec_string(state, source.ptr, -1, chunk.ptr, mode.ptr, 0) | 0;
  var message = rc === 0 ? '' : readCString(exports, exports.pa_errmsg(state));
  freeCString(exports, source);
  freeCString(exports, chunk);
  freeCString(exports, mode);
  exports.pa_destroy(state);
  if (rc !== 0) {
    throw new Error('pa_exec_string rc=' + rc + ' ' + message);
  }
  setStatus(jitRc === 0 ? '已执行（JIT 已装）' : '已执行（解释器，JIT rc=' + jitRc + '）');
}

/** 用已经编译好的实例跑求和；失败写到状态行。 */
function finish(result, holder) {
  try {
    runSum(result.instance.exports, holder);
  } catch (error) {
    setStatus(String(error && error.message ? error.message : error));
  }
}

/**
 * file:// 或 fetch 失败时停在这里。
 * 用户选中本地 wasm 后用 arrayBuffer 编译，不用 data: URL。
 */
function showPicker(imports, holder) {
  var row = document.getElementById('pick-row');
  var input = document.getElementById('wasm-file');
  row.hidden = false;
  setStatus('选择旁边的 pyawa_runtime.wasm');
  input.addEventListener('change', function () {
    var file = input.files && input.files[0];
    if (!file) {
      return;
    }
    setStatus('正在编译所选 wasm');
    file.arrayBuffer().then(function (bytes) {
      return WebAssembly.instantiate(bytes, imports);
    }).then(function (result) {
      finish(result, holder);
    }).catch(function (error) {
      setStatus(String(error && error.message ? error.message : error));
    });
  });
}

/**
 * http(s)：先 instantiateStreaming，失败再 fetch 成 ArrayBuffer 后 compile。
 * 两条都失败才落到文件选择。file:// 不尝试相对路径 fetch。
 */
function boot() {
  if (typeof createJit !== 'function') {
    setStatus('缺少 pyawa-jit.js（先跑 copy-wasm.sh）');
    return;
  }
  var holder = { memory: null };
  var jit = createJit(holder);
  var imports = makeImports(holder, jit);
  var protocol = location.protocol;
  if (protocol !== 'http:' && protocol !== 'https:') {
    showPicker(imports, holder);
    return;
  }
  WebAssembly.instantiateStreaming(fetch('pyawa_runtime.wasm'), imports).then(function (result) {
    finish(result, holder);
  }).catch(function () {
    return fetch('pyawa_runtime.wasm').then(function (response) {
      if (!response.ok) {
        throw new Error('fetch ' + response.status);
      }
      return response.arrayBuffer();
    }).then(function (bytes) {
      return WebAssembly.instantiate(bytes, imports);
    }).then(function (result) {
      finish(result, holder);
    }).catch(function () {
      showPicker(imports, holder);
    });
  });
}

boot();
