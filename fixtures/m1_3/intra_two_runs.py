# intra | Two copies in one CFG block have distinct source ranges.
def f():
    a = 7
    b = True
    pass
    c = a
    d = c
    e = 'middle'
    a = 7
    b = True
    pass
    c = a
    d = c
    return d
