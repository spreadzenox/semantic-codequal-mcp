# control | A return departing through a finally region is unsafe.
def f():
    try:
        a = 1
        return a
    finally:
        a = 2
