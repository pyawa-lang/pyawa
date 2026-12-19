# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# `MS-13` ② 的 `Lib/test/` 语料：`Lib/test/typinganndata/ann_module7.py`（逐字同步件）。
# 守 `from __future__ import annotations` ＋ 顶层常量 ＋ 空类体。
import test.typinganndata.ann_module7

m = test.typinganndata.ann_module7
size = m.DEFAULT_BUFFER_SIZE
has_cls = hasattr(m, "BufferedReader")
