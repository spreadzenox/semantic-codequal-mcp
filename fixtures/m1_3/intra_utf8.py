# intra | Exact source spans identify two repeated Unicode regions.
def f():
    a = 'été'
    b = a
    pass
    c = False
    d = b
    e = 42
    a = 'été'
    b = a
    pass
    c = False
    d = b
    return d
