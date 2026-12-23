pub fn canonicalize_sku(raw: &str) -> Result<String, String> {
    let cleaned = raw.trim().to_lowercase();
    if cleaned.is_empty() {
        return Err("sku is empty".to_string());
    }
    let mut out = String::new();
    let mut previous_dash = false;
    for ch in cleaned.chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            previous_dash = false;
        } else if matches!(ch, '-' | '_' | '/' | '.' | ' ') {
            if !previous_dash && !out.is_empty() {
                out.push('-');
                previous_dash = true;
            }
        }
    }
    let normalized = out.trim_matches('-');
    if normalized.is_empty() {
        return Err("sku has no usable characters".to_string());
    }
    Ok(normalized.to_ascii_uppercase())
}
