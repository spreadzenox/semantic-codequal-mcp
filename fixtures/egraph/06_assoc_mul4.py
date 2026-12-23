# egraph-fixture: v1
# egraph-category: algebra
# egraph-expected: equivalent
# egraph-contract: int,int,int,int -> int
def f(a, b, c, d):
    return ((a * b) * c) * d

def f(a, b, c, d):
    return a * (b * (c * d))
