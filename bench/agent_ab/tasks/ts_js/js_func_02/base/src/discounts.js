export function applyDiscounts(cart) {
  const subtotal = cart.reduce((sum, line) => sum + line.unitCents * line.quantity, 0);
  let rate = 0;
  if (subtotal >= 20000) {
    rate = 10;
  } else if (subtotal >= 10000) {
    rate = 5;
  }
  const discountCents = Math.floor((subtotal * rate) / 100);
  return {
    subtotalCents: subtotal,
    discountCents,
    totalCents: subtotal - discountCents,
  };
}
