# egraph-fixture: v1
# egraph-category: adversarial
# egraph-expected: non_equivalent
# egraph-contract: bool,int,int -> int
def f(c, a, b):
    if c:
        return a
    else:
        return b

def f(c, a, b):
    if c:
        return b
    else:
        return a
