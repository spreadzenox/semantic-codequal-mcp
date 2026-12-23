# egraph-fixture: v1
# egraph-category: adversarial
# egraph-expected: non_equivalent
# egraph-contract: none
def f(a):
    return 1.5 + a

def f(a):
    return a + 1.5
