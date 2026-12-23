# effect | Identical opcodes, right literal annotated as an external write by the test.
def f():
    a = 7
    x = 9
    pass
    y = a
    return y

def g():
    a = 7
    x = 9
    pass
    y = a
    return y
