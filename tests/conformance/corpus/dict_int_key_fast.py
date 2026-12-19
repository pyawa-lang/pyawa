# SPDX-FileCopyrightText: 2026 baitang-bt
# SPDX-License-Identifier: MIT OR Apache-2.0
# `dict` 整数键的哈希／比较快路（round 343）：只覆盖精确 `int` 且在 f64 无损范围内，
# 其余（bool／int 子类／外部 `__eq__`／超界大整数／float 键）必须与参照一致。
BIG = 10**25
BEYOND = 2**53 + 1

# ① 普通／`-1` 特例／大整数键
a = {1: 10, -1: 20, BIG: 30}[1]
b = {1: 10, -1: 20, BIG: 30}[-1]
c = {1: 10, -1: 20, BIG: 30}[BIG]

# ② bool 与 int 是同一个键（`True == 1`）
d = {1: "one", True: "true"}
e = d[1]
f = {1: "one"}[True]
g = len(d)

# ③ 外部对象的 `__hash__` 故意与 `hash(5)` 同值：桶必须对得上
class Picky:
    def __hash__(self):
        return hash(5)

    def __eq__(self, other):
        return other == 5


h = {Picky(): 77}[5]

# ④ int 子类自带 `__eq__`／`__hash__`：快路必须让路
class Intish(int):
    def __eq__(self, other):
        return int(self) == other

    def __hash__(self):
        return hash(int(self))


i = {Intish(7): 88}[7]

# ⑤ 超出 f64 无损范围的整数键（快路回落通用路）
j = {BEYOND: 99}[BEYOND]
k = len({BEYOND: 1, 2**53: 2})

# ⑥ float 键与 int 键同值同桶
m = {1: "x"}[1.0]
n = len({1.0: 1, 1: 2})
