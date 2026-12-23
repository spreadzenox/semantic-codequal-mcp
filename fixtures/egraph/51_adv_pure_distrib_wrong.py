# egraph-fixture: v1
# egraph-category: adversarial
# egraph-expected: non_equivalent
# egraph-contract: int,int,int -> int
def f(a, b, c):
    return (a + b) * c

def f(a, b, c):
    return a * c + b
