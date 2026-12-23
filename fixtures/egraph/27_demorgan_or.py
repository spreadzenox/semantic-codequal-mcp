# egraph-fixture: v1
# egraph-category: boolean
# egraph-expected: equivalent
# egraph-contract: bool,bool -> bool
def f(a, b):
    return not (a or b)

def f(a, b):
    return (not a) and (not b)
