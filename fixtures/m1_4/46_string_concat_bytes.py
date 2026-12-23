def join_bytes(chunks):
    blob = b""
    for chunk in chunks:
        blob += chunk
    return blob
