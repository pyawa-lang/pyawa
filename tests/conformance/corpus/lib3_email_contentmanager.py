# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# `MS-13` ② 的 `Lib/` 语料（第三批·批量覆盖）：被测代码即逐字同步的
# `Lib/email/contentmanager.py`（import 驱动）。
# 探针只读模块面：`__name__` ＋ 参照公开名在本侧命名空间中的存在性（有 `__all__` 时一并比对）。
import email.contentmanager

name = email.contentmanager.__name__
surface = str(sorted(n for n in ['ContentManager', 'binascii', 'email', 'get_and_fixup_unknown_message_content', 'get_message_content', 'get_non_text_content', 'get_text_content', 'quoprimime', 'raw_data_manager', 'set_bytes_content', 'set_message_content', 'set_text_content'] if hasattr(email.contentmanager, n)))
