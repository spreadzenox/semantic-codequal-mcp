def shadow(eval, getattr):
    return eval("x"), getattr(1, "x")
