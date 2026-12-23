# effect | Identical opcodes, right literal annotated as definite IO by the test.
def f():
    a = 1
    b = True
    pass
    c = a
    return c

def g():
    a = 1
    b = True
    pass
    c = a
    return c
