# egraph-fixture: v1
# egraph-category: control
# egraph-expected: equivalent
# egraph-contract: bool,bool -> int
def f(c, d):
    if c:
        return 1
    elif d:
        return 2
    else:
        return 3

def f(c, d):
    if not c:
        if d:
            return 2
        else:
            return 3
    else:
        return 1
