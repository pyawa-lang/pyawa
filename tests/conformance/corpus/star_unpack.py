# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# 星号解包的交错形态（第 224 轮）：元组／列表里"星号后面还有项"
t = (1, 2)
x = (*t, 3)
y = [*t, 4, 5]
z = [0, *t, 6]
print(str(len(x)) + "|" + str(x[2]) + "|" + str(len(y)) + "|" + str(y[3]) + "|" + str(z[0]) + str(z[3]))
