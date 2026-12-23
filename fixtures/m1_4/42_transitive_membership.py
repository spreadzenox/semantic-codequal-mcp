def has(items: list, x):
    if x in items:
        return 1
    return 0

def caller(items: list, x, n):
    c = 0
    for i in range(n):
        c += has(items, x)
    return c
