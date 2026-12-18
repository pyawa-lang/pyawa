# SPDX-FileCopyrightText: 2026 hyhpdyr
# SPDX-License-Identifier: MIT OR Apache-2.0
# 属性调用取方法位（W6-6）的语义钉子。
class C:
    def m(self, x=1):
        return x

    @staticmethod
    def st(x):
        return x + 1

    @classmethod
    def cm(cls, x):
        return cls.__name__ + str(x)

    @property
    def p(self):
        return lambda: 7

o = C()
a = o.m()
b = o.m(2)
c = C.st(3)
d = C.cm(4)
e = o.p()

class D(C):
    pass

f = D().m(5)

g = 0
try:
    C.m()
except TypeError:
    g = 1

class E:
    def __getattribute__(self, name):
        return lambda: 9

h = E().anything()
