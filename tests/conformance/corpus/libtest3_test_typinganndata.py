# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# `MS-13` ② 的 `Lib/test/` 语料（第三批）：被测代码即逐字同步的
# `Lib/test/typinganndata/__init__.py`（import 驱动）。探针只读模块面。
import test.typinganndata

m = test.typinganndata
name = m.__name__
surface = str(sorted(n for n in [] if hasattr(m, n)))
