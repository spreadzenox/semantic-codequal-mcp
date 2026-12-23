def temp_allocs(n):
    total = 0
    for i in range(n):
        pair = (i, i)
        total += pair[0]
    return total
