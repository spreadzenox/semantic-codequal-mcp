"""Money parsing helpers for payment imports."""


def parse_decimal_cents(raw):
    if not isinstance(raw, str):
        raise ValueError("amount must be a string")
    text = raw.strip().replace(",", "")
    if not text:
        raise ValueError("amount is empty")
    negative = text.startswith("-")
    if negative:
        text = text[1:]
    if "." in text:
        whole_text, frac_text = text.split(".", 1)
    else:
        whole_text, frac_text = text, ""
    if len(frac_text) > 2 or not whole_text.isdigit() or (frac_text and not frac_text.isdigit()):
        raise ValueError("invalid decimal amount")
    frac_text = (frac_text + "00")[:2]
    total = int(whole_text) * 100 + int(frac_text)
    return -total if negative else total
