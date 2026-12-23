"""Shopping cart pricing helpers."""


def apply_discounts(cart):
    """Apply percentage discount tiers to cart line dicts.

    Each line has sku, unit_cents and quantity.
    """
    subtotal = sum(line["unit_cents"] * line["quantity"] for line in cart)
    if subtotal >= 20000:
        rate = 10
    elif subtotal >= 10000:
        rate = 5
    else:
        rate = 0
    discount = (subtotal * rate) // 100
    return {
        "subtotal_cents": subtotal,
        "discount_cents": discount,
        "total_cents": subtotal - discount,
    }
