# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# `MS-13` ② 的 `Lib/` 语料（第三批·批量覆盖）：被测代码即逐字同步的
# `Lib/email/headerregistry.py`（import 驱动）。
# 探针只读模块面：`__name__` ＋ 参照公开名在本侧命名空间中的存在性（有 `__all__` 时一并比对）。
import email.headerregistry

name = email.headerregistry.__name__
surface = str(sorted(n for n in ['Address', 'AddressHeader', 'BaseHeader', 'ContentDispositionHeader', 'ContentTransferEncodingHeader', 'ContentTypeHeader', 'DateHeader', 'Group', 'HeaderRegistry', 'MIMEVersionHeader', 'MappingProxyType', 'MessageIDHeader'] if hasattr(email.headerregistry, n)))
