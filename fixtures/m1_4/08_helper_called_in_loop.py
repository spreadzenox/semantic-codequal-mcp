def helper(items: list):
    c = 0
    for x in items:
        c += 1
    return c

def caller(items: list, n):
    total = 0
    for i in range(n):
        total += helper(items)
    return total
