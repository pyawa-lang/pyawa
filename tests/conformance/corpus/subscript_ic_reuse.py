# SPDX-FileCopyrightText: 2026 baitang-bt
# SPDX-License-Identifier: MIT OR Apache-2.0
# 阶段 0 的下标形状 IC：同一 `BINARY_OP`／`STORE_SUBSCR` 点在不同容器类型间换路线，
# 以及类字典变更后必须重新判定（ADR-006 阶段 0 的语义回归）。
import collections


def get(o, k):
    return o[k]


def put(o, k, v):
    o[k] = v


# ① 同一个下标读点：list／dict／str／tuple／bytes／deque 轮流用。
total = 0
i = 0
while i < 30:
    total += get([7, 8, 9], 1)
    total += get({"a": 5}, "a")
    if get("abc", 2) == "c":
        total += 1
    total += get((1, 2, 3), 0)
    total += get(b"xyz", 1) - 100
    total += get(collections.deque([4, 5, 6]), 2)
    i += 1
x = total


# ② 同一个下标读点：`dict` 子类覆写 `__getitem__` 必须走用户方法（路线按类型分开记）。
class TenTimes(dict):
    def __getitem__(self, key):
        return dict.__getitem__(self, key) * 10


ten = TenTimes(a=1)
total = 0
i = 0
while i < 20:
    total += get(ten, "a")
    total += get({"a": 1}, "a")
    i += 1
y = total


# ③ 类字典改了 ⇒ 类型版本前进，缓存必须作废（不能沿用旧路线）。
class E:
    def __getitem__(self, key):
        return key


e = E()
before = get(e, 3)
E.__getitem__ = lambda self, key: key + 100
after = get(e, 3)


# ④ 同一个下标写点：list／dict／自定 `__setitem__` 轮流用。
class Sink:
    def __init__(self):
        self.last = None

    def __setitem__(self, key, value):
        self.last = (key, value)


sink = Sink()
lst = [0, 0, 0]
d = {}
put(lst, 1, 5)
put(d, "k", 6)
put(sink, "x", 7)
