# egraph-fixture: v1
# egraph-category: adversarial
# egraph-expected: non_equivalent
# egraph-contract: none
def f(a):
    print(a)
    return a

def f(a):
    return a
