# egraph-fixture: v1
# egraph-category: adversarial
# egraph-expected: non_equivalent
# egraph-contract: int,int -> bool
def f(a, b):
    return a == b

def f(a, b):
    return a != b
