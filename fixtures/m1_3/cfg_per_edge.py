# edges | The two branches use different SSA definitions live at their respective outgoing edges.
def f():
    a = 1
    b = 2
    if True:
        return a
    return b
