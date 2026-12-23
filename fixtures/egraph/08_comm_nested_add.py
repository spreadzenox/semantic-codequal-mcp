# egraph-fixture: v1
# egraph-category: algebra
# egraph-expected: equivalent
# egraph-contract: int,int,int -> int
def f(a, b, c):
    return (a + b) + c

def f(a, b, c):
    return b + (c + a)
