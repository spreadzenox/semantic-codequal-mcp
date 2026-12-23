# egraph-fixture: v1
# egraph-category: boolean
# egraph-expected: equivalent
# egraph-contract: bool,bool,bool -> bool
def f(a, b, c):
    return (a and b) and c

def f(a, b, c):
    return a and (b and c)
