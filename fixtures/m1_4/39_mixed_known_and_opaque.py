def mixed(items: list, opaque_fn, n):
    c = 0
    for i in range(n):
        c += len(items)
        c += opaque_fn(i)
    return c
