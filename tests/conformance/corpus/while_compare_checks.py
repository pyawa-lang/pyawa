# 本地 int 条件跳转超指令（W9-P3）语义钉子。
i = 0
a = 0
while i < 5:
    a += i
    i += 1

j = 0
b = 0
while j <= 3:
    b += 1
    j += 1

k = 10
c = 0
while k > 0:
    c += 1
    k -= 2

m = 0
d = 0
while m != 4:
    d += 1
    m += 1

# 非 int 条件必须回落原比较
n = 0
e = 0
while n < 3.5:
    e += 1
    n += 1
