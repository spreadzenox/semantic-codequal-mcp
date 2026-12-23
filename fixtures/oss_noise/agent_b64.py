import base64

from encoding import want_bytes


def encode_token(data):
    data = want_bytes(data)
    return base64.urlsafe_b64encode(data).rstrip(b"=")
