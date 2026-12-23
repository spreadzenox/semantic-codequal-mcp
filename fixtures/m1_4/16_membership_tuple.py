def contains(items: tuple, x, n):
    c = 0
    for i in range(n):
        if x in items:
            c += 1
    return c
