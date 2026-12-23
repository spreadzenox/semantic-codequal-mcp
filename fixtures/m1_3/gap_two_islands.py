# gap | Two edits separate three matching operation sequences.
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
    pass
    d = 'x'
    e = b
    f = d
    z = 'unique'
    g = 4
    h = f
    return h
