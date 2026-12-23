def make_counter():
    n = 0
    def step():
        nonlocal n
        n += 1
        return n
    return step
