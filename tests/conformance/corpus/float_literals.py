# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# 浮点字面量（第 127 轮）：都是常量池里的浮点 ✓
# （浮点**运算**还没接 ⇒ 运行期缺口另行登记，这里只守字面量 ✓）
assert 1.5 == 1.5
assert 2.0 == 2
assert 1e3 == 1000
print("ok")
