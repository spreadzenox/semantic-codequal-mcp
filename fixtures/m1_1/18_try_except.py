def read(data, key):
    try:
        value = data[key]
    except KeyError as error:
        return error
    else:
        return value
