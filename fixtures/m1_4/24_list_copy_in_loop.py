def copy_all(items: list, n):
    s = 0
    for i in range(n):
        local = list(items)
        s += len(local)
    return s
