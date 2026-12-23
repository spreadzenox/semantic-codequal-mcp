# alpha | Positional parameters and bound locals are renamed.
def f(a, /):
    first = a
    second = 2
    pass
    third = first
    return third

def g(b, /):
    fourth = b
    fifth = 2
    pass
    sixth = fourth
    return sixth
