# helper | A common literal stays in the helper body.
def f():
    a = 12
    b = a
    c = a
    return b

def g():
    a = 12
    b = a
    c = a
    return b
