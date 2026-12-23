def outer(arg):
    captured = arg
    def inner():
        return captured
    return inner()
