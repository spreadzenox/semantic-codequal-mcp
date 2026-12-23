# gap | An inserted unused assignment opens one affine gap.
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
    z = None
    d = 'x'
    e = b
    f = d
    g = 4
    h = f
    return h
