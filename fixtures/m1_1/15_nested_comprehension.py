def grid(n):
    return [(x, y) for x in range(n) for y in range(x) if y]
