# helper | A repeated literal disagreement reuses one parameter.
def f():
    a = 3
    b = 3
    c = b
    return c

def g():
    a = 4
    b = 4
    c = b
    return c
