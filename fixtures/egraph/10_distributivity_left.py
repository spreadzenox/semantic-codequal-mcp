# egraph-fixture: v1
# egraph-category: n4
# egraph-expected: equivalent
# egraph-contract: int,int,int -> int
def f(a, b, c):
    return c * (a + b)

def f(a, b, c):
    return c * a + c * b
