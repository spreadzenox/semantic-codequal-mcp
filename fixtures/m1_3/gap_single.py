# gap | One inserted pass is a single-column insertion.
def f():
    a = 1
    b = True
    c = a
    pass
    d = 'x'
    e = b
    f = d
    g = 4
    h = f
    return h

def g():
    a = 1
    b = True
    c = a
    pass
    d = 'x'
    pass
    e = b
    f = d
    g = 4
    h = f
    return h
