# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# `MS-13` ② 的 `Lib/` 语料（第三批·批量覆盖）：被测代码即逐字同步的
# `Lib/email/_parseaddr.py`（import 驱动）。
# 探针只读模块面：`__name__` ＋ 参照公开名在本侧命名空间中的存在性（有 `__all__` 时一并比对）。
import email._parseaddr

name = email._parseaddr.__name__
surface = str(sorted(n for n in ['AddressList', 'AddrlistClass', 'COMMASPACE', 'EMPTYSTRING', 'SPACE', 'mktime_tz', 'parsedate', 'parsedate_tz', 'quote', 'time'] if hasattr(email._parseaddr, n)))
declared = str(sorted(email._parseaddr.__all__))
