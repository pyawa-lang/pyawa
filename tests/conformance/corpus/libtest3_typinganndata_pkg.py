# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# `MS-13` ② 的 `Lib/test/` 语料：`Lib/test/typinganndata/__init__.py`（包驱动）。
import test.typinganndata as m

name = m.__name__
is_pkg = str(hasattr(m, '__path__'))
