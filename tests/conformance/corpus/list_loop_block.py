# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# list/tuple 迭代的 total += loop_var 块融合（W6-7）语义钉子。
xs = [1, 2, 3, 4, 5]
total = 0
for x in xs:
    total += x
a = total

ys = (10, 20, 30)
total = 0
for y in ys:
    total += y
b = total

# 非 int 元素必须回落原 body，并在错误前保留已完成的累加
mixed = [1, 2, "x", 4]
total = 0
try:
    for z in mixed:
        total += z
except TypeError:
    pass
c = total

# 循环变量最终值
last = 0
for last in xs:
    total += 0
d = last
