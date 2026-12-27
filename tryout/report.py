def readable(amount):
    """Text of a number of bytes for people."""
    names = ["B", "kB", "MB", "GB"]
    level = 0
    while amount >= 1000 and level < len(names) - 1:
        amount /= 1000
        level += 1
    return f"{amount:.1f} {names[level]}"
