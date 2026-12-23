def inner(items: list, x):
    if x in items:
        return 1
    return 0

def middle(items: list, x, n):
    c = 0
    for i in range(n):
        c += inner(items, x)
    return c

def top(items: list, x, n, p):
    c = 0
    for j in range(p):
        c += middle(items, x, n)
    return c
