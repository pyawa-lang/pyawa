# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# bytes（`P1-12`）：字面量 ＋ 拼接；探针用 `.hex()` 把它转成**跨语言可比**的字符串
# （harness 不重写 `repr` 的引号规则——那是第二处真相）
x = b'ab' + b'cd'
