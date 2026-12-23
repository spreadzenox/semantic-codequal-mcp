def slice_all(items: list, n):
    s = 0
    for i in range(n):
        local = items[:]
        s += len(local)
    return s
