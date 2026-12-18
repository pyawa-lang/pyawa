# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# 普通属性快路不得泄漏接收者引用（W4b-2c 修 W3a 缓存命中漏 release）。
import sys


class C:
    pass


o = C()
o.x = 1


def read(obj):
    n = 0
    i = 0
    while i < 200:
        n += obj.x
        i += 1
    return n


def write(obj):
    i = 0
    while i < 200:
        obj.x = 2
        i += 1


before = sys.getrefcount(o)
read(o)
x = sys.getrefcount(o) - before
write(o)
y = sys.getrefcount(o) - before
