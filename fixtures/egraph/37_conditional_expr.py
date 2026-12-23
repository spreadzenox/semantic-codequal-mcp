# egraph-fixture: v1
# egraph-category: control
# egraph-expected: equivalent
# egraph-contract: bool,int,int -> int
def f(c, a, b):
    return a if c else b

def f(c, a, b):
    if c:
        return a
    else:
        return b
