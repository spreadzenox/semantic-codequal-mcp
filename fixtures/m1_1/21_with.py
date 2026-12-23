def transform(manager, f):
    with manager as resource:
        result = f(resource)
    return result
