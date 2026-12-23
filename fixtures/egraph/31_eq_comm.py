# egraph-fixture: v1
# egraph-category: boolean
# egraph-expected: equivalent
# egraph-contract: int,int -> bool
def f(a, b):
    return a == b

def f(a, b):
    return b == a
