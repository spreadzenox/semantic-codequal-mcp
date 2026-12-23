def summarize(orders, refunds, rate):
    gross = 0
    for order in orders:
        if order.amount > 10 and order.status == "paid":
            gross += order.amount * rate + order.fee
    lost = 0
    for refund in refunds:
        if refund.amount > 10 and refund.status == "paid":
            lost += refund.amount * rate + refund.fee
    return gross - lost
