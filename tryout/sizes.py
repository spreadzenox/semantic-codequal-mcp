def human_size(count):
    """Text of a number of bytes for people."""
    units = ["B", "kB", "MB", "GB"]
    step = 0
    while count >= 1000 and step < len(units) - 1:
        count /= 1000
        step += 1
    return f"{count:.1f} {units[step]}"
