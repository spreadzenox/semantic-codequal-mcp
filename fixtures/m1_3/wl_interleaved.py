# wl | Independent operations interleave while dependencies stay ordered.
def f():
    a = 1
    b = a
    c = True
    d = c
    pass
    return b

def g():
    c = True
    a = 1
    d = c
    b = a
    pass
    return b
