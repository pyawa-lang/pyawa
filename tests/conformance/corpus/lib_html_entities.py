# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# `MS-13` ② 的 `Lib/` 语料：逐字同步的 `Lib/html/entities.py`（大字典字面量）。
import html.entities

amp = html.entities.name2codepoint["amp"]
name = html.entities.codepoint2name[38]
n_html5 = len(html.entities.html5)
