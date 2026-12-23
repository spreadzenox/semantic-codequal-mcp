# helper | Differing immutable literals become ordered parameters.
def f():
    a = 1
    b = a
    c = 5
    return b

def g():
    a = 2
    b = a
    c = 7
    return b
