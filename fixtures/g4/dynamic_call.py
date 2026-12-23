def dynamic(obj, x):
    return getattr(obj, "f")(x)

def transparent(x):
    return x
