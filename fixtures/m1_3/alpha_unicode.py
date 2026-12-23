# alpha | Different Unicode identifiers can bind the same value.
def f():
    île = 7
    été = île
    pass
    déjà = True
    return été

def g():
    ø = 7
    æ = ø
    pass
    ß = True
    return æ
