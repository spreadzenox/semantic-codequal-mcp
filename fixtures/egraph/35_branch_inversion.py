# egraph-fixture: v1
# egraph-category: control
# egraph-expected: equivalent
# egraph-contract: bool,int,int -> int
def f(c, a, b):
    if not c:
        return a
    else:
        return b

def f(c, a, b):
    if c:
        return b
    else:
        return a
