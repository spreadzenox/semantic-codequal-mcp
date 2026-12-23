const SYMBOLS = { USD: "$", EUR: "€", GBP: "£" };

export function formatMinorUnits(minorUnits, currency = "USD") {
  if (!Number.isInteger(minorUnits)) {
    throw new TypeError("minorUnits must be an integer");
  }
  const symbol = SYMBOLS[currency];
  if (!symbol) {
    throw new RangeError(`unsupported currency: ${currency}`);
  }
  const sign = minorUnits < 0 ? "-" : "";
  const absolute = Math.abs(minorUnits);
  const whole = Math.floor(absolute / 100);
  const cents = String(absolute % 100).padStart(2, "0");
  const digits = String(whole);
  let grouped = "";
  for (let index = 0; index < digits.length; index += 1) {
    if (index > 0 && (digits.length - index) % 3 === 0) {
      grouped += ",";
    }
    grouped += digits[index];
  }
  return `${sign}${symbol}${grouped}.${cents}`;
}
