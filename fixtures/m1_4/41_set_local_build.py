def dup(items: list, n):
    seen = set()
    c = 0
    for i in range(n):
        x = items[i]
        if x in seen:
            c += 1
        seen.add(x)
    return c
