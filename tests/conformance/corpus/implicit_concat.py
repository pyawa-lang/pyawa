# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# 隐式字符串拼接：相邻字面量合成一个常量（不产生拼接指令）
a = "ab" "cd"
b = "a" "b" "c"
c = "ab" "cd" + "ef"
