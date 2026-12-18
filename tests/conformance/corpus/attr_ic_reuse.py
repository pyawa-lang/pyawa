# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# 普通 LOAD_ATTR/STORE_ATTR 的 CodeObject 级缓存跨实例/跨调用复用（W4b-2c）。
class C:
    pass


a = C()
b = C()
a.x = 1
b.x = 2


def get(o):
    return o.x


def put(o, v):
    o.x = v


total = 0
i = 0
while i < 50:
    total += get(a)
    total += get(b)
    put(a, 3)
    put(b, 4)
    total += get(a)
    i += 1

x = total

# 不同插入顺序的同类型实例：位置缓存必须按键名校验，不能只看位置。
c = C()
c.z = 0
c.x = 6
total = 0
i = 0
while i < 20:
    total += get(a)
    total += get(b)
    total += get(c)
    i += 1
y = total
