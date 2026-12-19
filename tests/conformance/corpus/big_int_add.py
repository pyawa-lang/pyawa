# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# 大整数（`TS-45`）：`i64::MAX + 1` 装不进 `i64` ⇒ `pa_tointeger` 处理不了，
# 对拍靠 `AB-62` 的整数桥（`pa_tointstring`；`AB-62` 说 i64 内的也走它）
a = 9223372036854775807
x = a + 1
