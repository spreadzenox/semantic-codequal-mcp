def short_circuit(a, b, f):
    first = a and f(b)
    second = b or f(a)
    return first if a else second
