# exact | Explicit no-value return keeps its real source span.
def f():
    x = 3
    y = x
    pass
    z = None
    return

def g():
    x = 3
    y = x
    pass
    z = None
    return
