# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# `MS-13` ② 的 `Lib/test/` 语料：正文逐字取自
#   Lib/test/libregrtest/filter.py 第 30–33 行
def get_match_tests():
    global _test_patterns
    return _test_patterns

empty = str(get_match_tests())
