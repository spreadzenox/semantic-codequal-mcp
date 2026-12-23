# egraph-fixture: v1
# egraph-category: algebra
# egraph-expected: equivalent
# egraph-contract: int,int -> int
def f(a, b):
    x = a + b
    return x

def f(a, b):
    return b + a
