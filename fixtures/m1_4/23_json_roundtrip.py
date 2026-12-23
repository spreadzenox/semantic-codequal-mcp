import json

def roundtrip(payload, n):
    for i in range(n):
        encoded = json.dumps(payload)
        decoded = json.loads(encoded)
    return decoded
