def parameters(a: int, /, b=1, *args, named=False, **kwargs):
    return a, b, args, named, kwargs
