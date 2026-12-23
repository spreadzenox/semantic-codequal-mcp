# alpha | Consistent renaming preserves the use-def pattern.
def f():
    a = 1
    b = True
    pass
    c = a
    d = c
    return d

def g():
    one = 1
    flag = True
    pass
    copy = one
    last = copy
    return last
