def tetra(n):
    c = 0
    for i in range(n):
        for j in range(i):
            for k in range(j):
                c += 1
    return c
