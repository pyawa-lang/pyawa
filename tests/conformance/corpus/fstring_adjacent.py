# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# f-string 与相邻普通字符串合并（前导并进第一段、后接并进最后一段）
c = 7
a = "x" f"y{c}"
b = f"y{c}" "x"
d = "a" "b" f"c{c}"
