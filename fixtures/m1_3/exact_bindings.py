# exact | Identical statement bytes across functions.
def f():
    a = 1
    b = True
    pass
    c = 'tea'
    d = a
    return d

def g():
    a = 1
    b = True
    pass
    c = 'tea'
    d = a
    return d
