def triangle(n):
    pairs = []
    for i in range(n):
        for j in range(i):
            pairs.append((i, j))
    return pairs
