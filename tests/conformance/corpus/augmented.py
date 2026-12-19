# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# 增强赋值（第 219 轮）：不可变类型 + list 的**就地** `+=`（别名可见）
x = 1
x += 41
y = 7
y -= 2
y *= 3
y //= 5
s = 'a'
s += 'b'
items = [1, 2]
alias = items
items += [3]
# 目标只求值一次：下标目标里的表达式只应算一次（用列表项当"计数器"）
box = [0]
keys = [0]
box[keys[0]] += 10
