# egraph-fixture: v1
# egraph-category: n4
# egraph-expected: equivalent
# egraph-contract: int,int,int -> int
def f(a, b, c):
    return (a + b) * c

def f(a, b, c):
    return a * c + b * c
