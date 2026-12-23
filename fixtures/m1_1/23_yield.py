def lines(items):
    for item in items:
        received = yield item
        yield received
