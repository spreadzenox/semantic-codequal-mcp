# alpha | A renamed local is rebound twice.
def f():
    a = 1
    a = 2
    pass
    b = a
    c = None
    return b

def g():
    long = 1
    long = 2
    pass
    next = long
    empty = None
    return next
