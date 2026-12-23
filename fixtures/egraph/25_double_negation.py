# egraph-fixture: v1
# egraph-category: boolean
# egraph-expected: equivalent
# egraph-contract: bool -> bool
def f(a):
    return not (not a)

def f(a):
    return a
