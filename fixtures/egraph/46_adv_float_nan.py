# egraph-fixture: v1
# egraph-category: adversarial
# egraph-expected: non_equivalent
# egraph-contract: none
def f(a):
    return (0.0 / 0.0) * a

def f(a):
    return 0.0 / 0.0
