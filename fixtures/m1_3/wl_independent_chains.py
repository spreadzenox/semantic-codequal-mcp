# wl | Two disjoint SSA dependency chains exchange order.
def f():
    a = 1
    c = a
    b = True
    d = b
    pass
    return c

def g():
    b = True
    d = b
    a = 1
    c = a
    pass
    return c
