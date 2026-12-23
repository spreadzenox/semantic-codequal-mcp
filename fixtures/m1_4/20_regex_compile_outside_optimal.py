import re

def scan(pat, text):
    r = re.compile(pat)
    return r.search(text)
