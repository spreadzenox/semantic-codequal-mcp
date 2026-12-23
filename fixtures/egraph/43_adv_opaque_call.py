# egraph-fixture: v1
# egraph-category: adversarial
# egraph-expected: non_equivalent
# egraph-contract: none
def f(a):
    return opaque(a)

def f(a):
    return a
