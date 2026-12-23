def call(callback, clean):
    try:
        return callback()
    finally:
        clean()
