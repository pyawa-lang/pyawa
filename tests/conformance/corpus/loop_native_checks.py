# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# 原生 range 块融合的语义钉子（W4b-5）：循环变量每轮绑定、循环后 locals 可见、
# AddConst/AddAttr/StoreAttr 三种融合 body 的最终值。
class C:
    pass


o = C()
o.x = 2

n = 0
for _ in range(5):
    n += 1
x = n
y = _

m = 0
for _ in range(5):
    m += o.x
z = m

o.x = 0
for _ in range(5):
    o.x = 2
v = o.x


def f():
    q = 0
    for _ in range(5):
        q += 1
    return _


w = f()
