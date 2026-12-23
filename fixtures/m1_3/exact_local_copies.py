# exact | SSA copies preserve the same binding dependencies.
def f():
    x = 4
    y = x
    pass
    z = y
    w = False
    return z

def g():
    x = 4
    y = x
    pass
    z = y
    w = False
    return z
