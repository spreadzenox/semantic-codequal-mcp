# egraph-fixture: v1
# egraph-category: boolean
# egraph-expected: equivalent
# egraph-contract: bool,bool -> bool
def f(a, b):
    return not (a and b)

def f(a, b):
    return (not a) or (not b)
