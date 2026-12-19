<!--
SPDX-FileCopyrightText: 2026 baitang-bt
SPDX-License-Identifier: MIT OR Apache-2.0
-->
# 跨语言基准报告（2026-12-08 · 代码 HEAD `8391f6a`）

> **非规范**：本文件是**一次性测量的历史记录**，不是判据。里程碑判据的唯一出处是
> `docs/PLAN-milestones.md` §6；性能门槛的常设探针是 `tools/bench_recursion.py`／
> `tools/bench_general.py`，本文件**不替代**它们。
> 测量时 `git` HEAD 为 `8391f6a`；其后的 `20dae09` 与本次报告的落盘提交都**只动文档**，
> 二进制未变，因此数字对当前代码仍然成立。

## 一句话结论

pyawa 在 Python 语义兼容的实现里，**调用路径相对 CPython 3.14 是 9.29× 慢**（几何均值，
5 个负载），而**启动快 2.6×、峰值内存少 31%**；与同为新目标的对照实现 PUC Lua 5.4.7 相比
几何均值 **25.78×** 慢（循环 32.7×、`dict` 取值 187×），与 JIT 系（LuaJIT／Node）
不在一个数量级。

## 测量条件

| 项 | 值 |
|---|---|
| 机器 | Apple M4（10 核），24 GB，macOS 26.6.2 |
| pyawa | `perf/b-struct` @ `8391f6a`，`cargo build --release`（opt-level 3） |
| CPython | 3.14.4（python.org 构建） |
| Lua | 5.4.7 官方 tarball，`make macosx`（`-O2`），源码编译到临时目录 |
| LuaJIT | 2.1 分支（2026 构建），`make`，同上 |
| Node | 24.18.0 |
| Ruby | 2.6.10（macOS 系统自带） |
| Perl | 5.34.1 |
| Rust | 1.99.1，`rustc -O`（**编译期下界，仅作对照**） |

**为什么用进程 CPU 时间而不是墙钟**：测量期间宿主上有第三方程序占用 98% CPU
（Steam）与 WindowServer 23%，墙钟抖到 4–8 倍；改取 `getrusage(RUSAGE_CHILDREN)` 的
`utime+stime` 增量后，两轮独立测量（9 轮与 15 轮）逐项稳定在 1% 内。表里所有数字都是
**15 轮中位数**，且每轮各语言交替执行，避免频率漂移偏向某个实现。

**为什么不用沙盒跑**：沙盒对 CPython 有可测量的系统性惩罚（同一探针 `fib(26)`
6.1 ms → 46.5 ms），会把比值整体扭曲。全部测量在沙盒外执行。

## 负载（5 个形态）

| 探针 | 内容 | 规模 |
|---|---|---|
| `fib26` | 朴素递归斐波那契 | 635 621 次调用 |
| `sumr900` | 深度 900 的线性递归求和 | 901 次调用 |
| `loop_sum` | `while` 循环累加 `s += i` | 1 000 000 次迭代 |
| `method_call` | 实例方法调用取字段并累加 | 200 000 次 |
| `dict_lookup` | `d[i & 1023]` 取值并累加（表 1024 项） | 200 000 次 |

各语言实现**逐行同形**（Lua/Ruby/Perl 用 `while` 而非 `for`，以对齐 pyawa 的迭代成本）。

## 表 1：单次操作成本（ns/op，越低越好）

| 探针 | **pyawa** | CPython 3.14 | Lua 5.4.7 | LuaJIT 2.1 | Node 24 | Ruby 2.6 | Perl 5.34 | Rust -O |
|---|---|---|---|---|---|---|---|---|
| `fib26` | **93** | 9 | 4 | 1 | 2 | 11 | 51 | 1 |
| `sumr900` | **448** | 40 | 46 | 12 | 33 | 27 | 216 | 8 |
| `loop_sum` | **112** | 21 | 3 | 1 | 2 | 20 | 25 | 1 |
| `method_call` | **118** | 19 | 13 | 0 | 2 | 23 | 77 | 1 |
| `dict_lookup` | **671** | 35 | 4 | 1 | 5 | 32 | 62 | 4 |

## 表 2：相对 CPython 3.14（倍数，<1 表示更快）

| 探针 | **pyawa** | Lua 5.4.7 | LuaJIT 2.1 | Node 24 | Ruby 2.6 | Perl 5.34 | Rust -O |
|---|---|---|---|---|---|---|---|
| `fib26` | **9.76×** | 0.47× | 0.11× | 0.17× | 1.15× | 5.36× | 0.06× |
| `sumr900` | **11.22×** | 1.14× | 0.31× | 0.81× | 0.67× | 5.42× | 0.19× |
| `loop_sum` | **5.36×** | 0.16× | 0.06× | 0.07× | 0.95× | 1.21× | 0.06× |
| `method_call` | **6.18×** | 0.68× | 0.02× | 0.11× | 1.23× | 4.05× | 0.05× |
| `dict_lookup` | **19.03×** | 0.10× | 0.02× | 0.15× | 0.92× | 1.77× | 0.12× |
| **几何均值** | **9.29×** | 0.36× | 0.055× | 0.177× | 0.963× | 3.02× | 0.083× |

## 表 3：启动与内存

| 指标 | **pyawa** | CPython 3.14 | Lua 5.4.7 | LuaJIT 2.1 | Node 24 | Ruby 2.6 | Perl 5.34 | Rust -O |
|---|---|---|---|---|---|---|---|---|
| 空脚本启动（CPU ms） | **4.2** | 11.1 | 1.1 | 1.1 | 18.3 | 37.4 | 2.1 | 1.1 |
| 空脚本启动（墙钟 ms） | **5.0** | 12.5 | 1.8 | 1.8 | 19.3 | 41.9 | 2.7 | 1.8 |
| 峰值 RSS（MB，跑完 5 个探针） | **10.3** | 14.9 | 1.8 | 2.0 | 51.1 | 28.2 | 5.7 | 1.6 |

启动取 11 轮中位；RSS 用 `/usr/bin/time -l` 的 `maximum resident set size`。

## 对照新目标：与 PUC Lua 5.4「同量级」

2026-12-08 的性能目标已改为**与 PUC Lua 5.4 同量级**（`REQUIREMENTS.md` 性能行，
数值门**待定**——当时本机没有 `lua` 可执行文件，对照基线未实测）。本报告补上的正是这条基线：

| 探针 | pyawa / Lua 5.4.7 | 说明 |
|---|---|---|
| `fib26` | **20.76×** | 调用机制差距 |
| `sumr900` | **9.85×** | 本轮战役主攻方向，唯一进个位数的一项 |
| `loop_sum` | **32.72×** | 字节码分发＋算术路径 |
| `method_call` | **9.10×** | 与调用机制同量级 |
| `dict_lookup` | **187.15×** | 参见下节的固定开销问题 |
| **几何均值** | **25.78×** | |

同时把 Lua 5.4 本身对齐到 CPython：`loop_sum` 0.164×、`dict_lookup` 0.102×、
`fib26` 0.470×、`method_call` 0.679×，只有 `sumr900`（1.139×）与 CPython 持平。
即：**Lua 的快不在调用，而在循环分发与容器取值**——这恰好是 pyawa 差距最大的两处。

「同量级」若按 1–3× 理解，当前 25.78× 还差**一个数量级**；若只要求「同一个数量级以内」
（<10×），则需要把 `loop_sum` 与 `dict_lookup` 两项拉到与 `sumr900` 近似的水平。

## 能说的与不能说的

**能说的（可作为成果）**

- 调用路径战役的目标达成：`fib(26)` 从起点 **18.75×** 降到 **9.76×**；`sumr(900)` 从
  **13.2×** 降到 **11.2×**。门槛探针 `tools/bench_recursion.py` 单独跑时是 **9.76×／9.27×**
  （它一个进程只跑一个探针）；本文件两个探针同进程，`sumr` 会带上前面 `fib` 用过的
  帧池与页，故 **11.2× 与 9.27× 是同一实现的两次不同取法，不矛盾，也不能混用**。
- **启动比 CPython 快 2.6×**，快于 Node（4.4×）与 Ruby（8.9×）。
- **峰值内存比 CPython 少 31%**，比 Node 少 80%、比 Ruby 少 63%。

**必须一起说的**

- 在**全部 5 个计算探针上，pyawa 慢于所有被测语言**，包括几何均值 **9.29×** 对 Perl 的 **3.02×**。
  也就是说：**相对 CPython 是慢 9.29 倍，不是快**。
- 与纯解释器的 Lua 5.4.7 相比：循环 **32.7×**（112 vs 3 ns）、`dict` 取值 **187×**、
  `fib` **20.8×**；但深递归 `sumr(900)` 只差 **9.7×**（448 vs 46 ns）——这恰好是本轮战役
  的主攻方向，也是唯一接近纯解释器水准的一项。
- LuaJIT／Node 是 **JIT**，与树遍历解释器不是同一技术路线；Rust 是编译期下界。
  三者只作坐标，不应并进「同档位比较」的结论里。

## 顺带量出的下一个靶子：`BINARY_SUBSCR` 的固定开销

`dict` 取值 671 ns/op（19.03× CPython）是整张表最差的一项。做了规模扫描，排除「散列退化」：

| dict 规模 | 8 | 64 | 1024 | 16384 |
|---|---|---|---|---|
| pyawa | 500 ns | 487 ns | 674 ns | 736 ns |
| CPython 3.14 | 41 ns | 42 ns | 40 ns | 41 ns |

**只有 8 个键也要 500 ns**，且 `d.get(k)` 更慢（877 ns）。⇒ 成本在**每次下标的固定路径**上
（走一遍泛型 `__getitem__` 协议，没有 CPython 的自适应特化），不在哈希表实现。
`dict` 内部早在 round 42 已改成惰性哈希索引（10 万项建表 0.275 s），因此这一项不是数据结构的账。

## 复现

```bash
# pyawa
cargo build --release -p pyawa-runtime --bin pyawa
./target/release/pyawa <探针>.py
python3.14 <探针>.py          # 对照
# 其它语言：按附录源码直接跑，输出 "<探针名> <秒>"
```

汇总器对每个（语言 × 探针）交替执行 15 轮，取中位数；启动与 RSS 另有 11 轮／单次测量。
本次测量用的探针与原始数据放在**临时目录**（未入库），源码照录于附录，可直接重建。

## 附录：探针源码

Python（pyawa 与 CPython 共用；`bench.py`）

```python
import time

def fib(n):
    if n < 2:
        return n
    return fib(n - 1) + fib(n - 2)

def sumr(n):
    if n == 0:
        return 0
    return n + sumr(n - 1)

class Box:
    def __init__(self):
        self.x = 0
    def read(self):
        return self.x
    def write(self, v):
        self.x = v

def loop_sum(n):
    s = 0
    i = 0
    while i < n:
        s = s + i
        i = i + 1
    return s

def method_calls(box, n):
    acc = 0
    for _ in range(n):
        acc = acc + box.read()
    return acc

def dict_lookup(d, n):
    acc = 0
    for i in range(n):
        acc = acc + d[i & 1023]
    return acc

def timeit(name, fn):
    t0 = time.perf_counter()
    fn()
    t1 = time.perf_counter()
    print("%s %.6f" % (name, t1 - t0))

d = {}
for i in range(1024):
    d[i] = i

timeit("fib26", lambda: fib(26))
timeit("sumr900", lambda: sumr(900))
timeit("loop_sum", lambda: loop_sum(1000000))
box = Box()
timeit("method_call", lambda: method_calls(box, 200000))
timeit("dict_lookup", lambda: dict_lookup(d, 200000))
```

Lua 5.4 / LuaJIT（`bench.lua`；计时用 CPU 时钟，与其它语言的墙钟在单线程下等价）

```lua
local function fib(n)
  if n < 2 then return n end
  return fib(n - 1) + fib(n - 2)
end

local function sumr(n)
  if n == 0 then return 0 end
  return n + sumr(n - 1)
end

local Box = {}
Box.__index = Box
function Box.new() return setmetatable({x = 0}, Box) end
function Box:read() return self.x end
function Box:write(v) self.x = v end

local function loop_sum(n)
  local s, i = 0, 0
  while i < n do
    s = s + i
    i = i + 1
  end
  return s
end

local function method_calls(b, n)
  local acc = 0
  for _ = 1, n do acc = acc + b:read() end
  return acc
end

local function dict_lookup(d, n)
  local acc = 0
  for i = 0, n - 1 do acc = acc + d[i % 1024] end
  return acc
end

local function timeit(name, fn)
  local t0 = os.clock()
  fn()
  local t1 = os.clock()
  print(string.format("%s %.6f", name, t1 - t0))
end

local d = {}
for i = 0, 1023 do d[i] = i end

timeit("fib26", function() fib(26) end)
timeit("sumr900", function() sumr(900) end)
timeit("loop_sum", function() loop_sum(1000000) end)
local box = Box.new()
timeit("method_call", function() method_calls(box, 200000) end)
timeit("dict_lookup", function() dict_lookup(d, 200000) end)
```

Node 24（`bench.js`）

```javascript
function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
function sumr(n) { return n === 0 ? 0 : n + sumr(n - 1); }

class Box {
  constructor() { this.x = 0; }
  read() { return this.x; }
  write(v) { this.x = v; }
}

function loop_sum(n) {
  let s = 0, i = 0;
  while (i < n) { s = s + i; i = i + 1; }
  return s;
}
function method_calls(b, n) { let acc = 0; for (let i = 0; i < n; i++) acc = acc + b.read(); return acc; }
function dict_lookup(d, n) { let acc = 0; for (let i = 0; i < n; i++) acc = acc + d.get(i & 1023); return acc; }

function timeit(name, fn) {
  const t0 = process.hrtime.bigint();
  fn();
  const t1 = process.hrtime.bigint();
  console.log(`${name} ${Number(t1 - t0) / 1e9}`);
}

const d = new Map();
for (let i = 0; i < 1024; i++) d.set(i, i);
const box = new Box();
timeit("fib26", () => fib(26));
timeit("sumr900", () => sumr(900));
timeit("loop_sum", () => loop_sum(1000000));
timeit("method_call", () => method_calls(box, 200000));
timeit("dict_lookup", () => dict_lookup(d, 200000));
```

Ruby 2.6（`bench.rb`；循环用 `while` 以对齐 pyawa）

```ruby
def fib(n)
  return n if n < 2
  fib(n - 1) + fib(n - 2)
end

def sumr(n)
  return 0 if n == 0
  n + sumr(n - 1)
end

class Box
  def initialize; @x = 0; end
  def read; @x; end
  def write(v); @x = v; end
end

def loop_sum(n)
  s = 0
  i = 0
  while i < n
    s = s + i
    i = i + 1
  end
  s
end

def method_calls(b, n)
  acc = 0
  i = 0
  while i < n
    acc = acc + b.read
    i = i + 1
  end
  acc
end

def dict_lookup(d, n)
  acc = 0
  i = 0
  while i < n
    acc = acc + d[i & 1023]
    i = i + 1
  end
  acc
end

def timeit(name, &blk)
  t0 = Process.clock_gettime(Process::CLOCK_MONOTONIC)
  blk.call
  t1 = Process.clock_gettime(Process::CLOCK_MONOTONIC)
  printf("%s %.6f\n", name, t1 - t0)
end

d = {}
1024.times { |i| d[i] = i }
box = Box.new

timeit("fib26") { fib(26) }
timeit("sumr900") { sumr(900) }
timeit("loop_sum") { loop_sum(1000000) }
timeit("method_call") { method_calls(box, 200000) }
timeit("dict_lookup") { dict_lookup(d, 200000) }
```

Perl 5.34（`bench.pl`；`no warnings "recursion"` 只为消掉深度递归提示）

```perl
use strict;
no warnings "recursion";
use Time::HiRes qw(time);

sub fib {
    my $n = shift;
    return $n if $n < 2;
    return fib($n - 1) + fib($n - 2);
}

sub sumr {
    my $n = shift;
    return 0 if $n == 0;
    return $n + sumr($n - 1);
}

package Box;
sub new { my $c = shift; return bless { x => 0 }, $c; }
sub read { return $_[0]->{x}; }
sub write { $_[0]->{x} = $_[1]; }
package main;

sub loop_sum {
    my $n = shift;
    my ($s, $i) = (0, 0);
    while ($i < $n) { $s = $s + $i; $i = $i + 1; }
    return $s;
}

sub method_calls {
    my ($b, $n) = @_;
    my $acc = 0;
    my $i = 0;
    while ($i < $n) { $acc = $acc + $b->read; $i = $i + 1; }
    return $acc;
}

sub dict_lookup {
    my ($d, $n) = @_;
    my $acc = 0;
    my $i = 0;
    while ($i < $n) { $acc = $acc + $d->{ $i & 1023 }; $i = $i + 1; }
    return $acc;
}

sub timeit {
    my ($name, $fn) = @_;
    my $t0 = time();
    $fn->();
    my $t1 = time();
    printf("%s %.6f\n", $name, $t1 - $t0);
}

my %d;
$d{$_} = $_ for 0 .. 1023;
my $box = Box->new;

timeit("fib26", sub { fib(26) });
timeit("sumr900", sub { sumr(900) });
timeit("loop_sum", sub { loop_sum(1000000) });
timeit("method_call", sub { method_calls($box, 200000) });
timeit("dict_lookup", sub { dict_lookup(\%d, 200000) });
```

Rust 1.99（`bench.rs`；`black_box` 只为阻止 LLVM 把循环折成闭式解，
否则 `sumr`／`loop_sum` 会被编译期算完，测出 0）

```rust
use std::collections::HashMap;
use std::hint::black_box;
use std::time::Instant;

#[inline(never)]
fn fib(n: u64) -> u64 {
    if n < 2 {
        return n;
    }
    fib(black_box(n - 1)) + fib(black_box(n - 2))
}

#[inline(never)]
fn sumr(n: u64) -> u64 {
    if n == 0 {
        return 0;
    }
    black_box(n) + sumr(black_box(n - 1))
}

struct Boxx {
    x: i64,
}

impl Boxx {
    #[inline(never)]
    fn read(&self) -> i64 {
        self.x
    }
    #[allow(dead_code)]
    fn write(&mut self, v: i64) {
        self.x = v;
    }
}

#[inline(never)]
fn loop_sum(n: u64) -> u64 {
    let mut s = 0u64;
    let mut i = 0u64;
    while i < n {
        s = black_box(s + i);
        i = black_box(i + 1);
    }
    s
}

#[inline(never)]
fn method_calls(b: &Boxx, n: u64) -> i64 {
    let mut acc = 0;
    for _ in 0..n {
        acc = black_box(acc + b.read());
    }
    acc
}

#[inline(never)]
fn dict_lookup(d: &HashMap<u64, u64>, n: u64) -> u64 {
    let mut acc = 0;
    for i in 0..n {
        acc = black_box(acc + d[&(black_box(i) & 1023)]);
    }
    acc
}

fn timeit<F: FnOnce() -> u64>(name: &str, f: F) {
    let t0 = Instant::now();
    let out = f();
    let secs = t0.elapsed().as_secs_f64();
    black_box(out);
    println!("{} {:.6}", name, secs);
}

fn main() {
    let mut d = HashMap::new();
    for i in 0..1024u64 {
        d.insert(i, i);
    }
    let b = Boxx { x: 0 };
    timeit("fib26", || fib(black_box(26)));
    timeit("sumr900", || sumr(black_box(900)));
    timeit("loop_sum", || loop_sum(black_box(1_000_000)));
    timeit("method_call", || method_calls(black_box(&b), black_box(200_000)) as u64);
    timeit("dict_lookup", || dict_lookup(black_box(&d), black_box(200_000)));
}
```

## 引用来源与协议

| 来源 | 用了什么 | 协议 | 商用注意 |
|---|---|---|---|
| [lua/lua 5.4.7](https://www.lua.org/ftp/lua-5.4.7.tar.gz) | 官方 tarball 源码编译出的 `lua` 可执行文件，作纯解释器对照臂（**未复制任何代码**） | MIT | 保留版权与许可声明即可 |
| [LuaJIT/LuaJIT](https://github.com/LuaJIT/LuaJIT)（`v2.1` 分支） | 同法编译出的 `luajit`，作 JIT 对照臂（**未复制任何代码**） | MIT | 同上 |

两者都只编译到临时目录、未安装进系统，仓库内不含其任何代码或产物。
