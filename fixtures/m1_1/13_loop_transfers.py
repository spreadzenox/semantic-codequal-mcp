def first_nonnegative(items):
    for item in items:
        if item < 0:
            continue
        if item is not None:
            break
    else:
        return None
    return item
