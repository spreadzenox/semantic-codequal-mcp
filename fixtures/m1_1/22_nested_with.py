def nested(first, second):
    with first as left, second as right:
        return left, right
