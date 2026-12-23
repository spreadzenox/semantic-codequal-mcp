pub fn slugify(input: &str) -> Result<String, String> {
    let trimmed = input.trim().to_lowercase();
    if trimmed.is_empty() {
        return Err("input is empty".to_string());
    }
    let mut out = String::new();
    let mut dash = false;
    for ch in trimmed.chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    let slug = out.trim_matches('-').to_string();
    if slug.is_empty() {
        return Err("input has no usable characters".to_string());
    }
    Ok(slug)
}
