# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# Frame 复用池（W6-10：池帧留在 live/GC 链、GC 跳过）的语义钉子。
import gc
import sys

def leaf():
    return sys._getframe()

def nested(n):
    if n:
        return nested(n - 1)
    return leaf()

fr = nested(4)
a = fr.f_code.co_name
b = fr.f_lineno >= 0
del fr
gc.collect()

# 大批调用会让帧反复进池/复用；期间必须有 GC 也不会崩
for _ in range(3000):
    nested(2)
gc.collect()

def boom():
    raise ValueError("x")

try:
    boom()
except ValueError as e:
    c = e.__traceback__ is not None
gc.collect()
