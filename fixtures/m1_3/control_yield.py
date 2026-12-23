# control | Yield and resume cross the generator boundary.
def f():
    a = 1
    yield a
    a = 2
    return a
