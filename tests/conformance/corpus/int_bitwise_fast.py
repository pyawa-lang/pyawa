# SPDX-FileCopyrightText: 2026 baitang-bt
# SPDX-License-Identifier: MIT OR Apache-2.0
# `int` 位运算的标签快路（round 342）：AND／OR／XOR 在 i64 上直接算，
# 但非精确 `int`（bool／int 子类／大整数）必须回落通用路 —— 覆写的 `__and__` 不能被跳过。
BIG = 10**25


class Sub(int):
    def __and__(self, other):
        return 777

    def __or__(self, other):
        return 888

    def __xor__(self, other):
        return 999


# ① 正数／负数／零：二补语语义与参照一致
a = (5 & 3) + (5 | 3) + (5 ^ 3)
b = (-5 & 3) + (-5 | 3) + (-5 ^ 3)
c = (0 & 7) + (0 | 7) + (0 ^ 7)

# ② 超出 i64 的大整数：必须回落通用路并给出正确结果
d = BIG & 0xFFFF
e = BIG ^ BIG

# ③ `bool` 是 `int` 的子类但不能吃快路：结果类型仍是 `int`
f = (True & 3) + (False | 5) + (True ^ True)
f_type = (True & 3).__class__.__name__

# ④ `int` 子类覆写 `__and__`／`__or__`／`__xor__`：快路必须让路
s = Sub(5)
g = (s & 3) + (s | 3) + (s ^ 3)

# ⑤ 就地位运算（`NB_INPLACE_AND` 一族）在精确 `int` 上照旧走快路
x = 6
x &= 3
x |= 8
x ^= 1
