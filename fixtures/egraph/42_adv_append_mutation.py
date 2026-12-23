# egraph-fixture: v1
# egraph-category: adversarial
# egraph-expected: non_equivalent
# egraph-contract: none
def f(xs):
    xs.append(1)
    return 0

def f(xs):
    return 0
