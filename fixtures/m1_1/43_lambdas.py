def make(a):
    return lambda x=(lambda: a): x()
