# wl | Independent int and string definitions switch order.
def f():
    a = 1
    b = 'x'
    c = True
    pass
    return a

def g():
    b = 'x'
    c = True
    a = 1
    pass
    return a
