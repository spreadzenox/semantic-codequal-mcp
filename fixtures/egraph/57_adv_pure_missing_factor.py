# egraph-fixture: v1
# egraph-category: adversarial
# egraph-expected: non_equivalent
# egraph-contract: int,int -> int
def f(a, b):
    return a * (b + 1)

def f(a, b):
    return a * b + 1
