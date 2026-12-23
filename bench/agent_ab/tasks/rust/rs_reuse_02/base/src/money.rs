pub fn parse_cents(raw: &str) -> Result<i64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("amount is empty".to_string());
    }
    let (negative, digits) = if let Some(rest) = trimmed.strip_prefix('-') {
        (true, rest)
    } else {
        (false, trimmed)
    };
    let cleaned = digits.replace(',', "");
    let mut parts = cleaned.split('.');
    let whole_text = parts.next().ok_or_else(|| "invalid whole amount".to_string())?;
    let frac_text = parts.next();
    if parts.next().is_some() {
        return Err("invalid decimal amount".to_string());
    }
    let whole: i64 = whole_text.parse().map_err(|_| "invalid whole amount".to_string())?;
    if whole < 0 {
        return Err("invalid whole amount".to_string());
    }
    let mut frac: i64 = 0;
    if let Some(text) = frac_text {
        if text.len() > 2 {
            return Err("too many decimal places".to_string());
        }
        let padded = format!("{:0<2}", text);
        frac = padded.parse().map_err(|_| "invalid fraction".to_string())?;
    }
    let total = whole * 100 + frac;
    Ok(if negative { -total } else { total })
}
