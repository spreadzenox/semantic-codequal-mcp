fn valid_day(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(|b| b.is_ascii_digit())
        && bytes[5..7].iter().all(|b| b.is_ascii_digit())
        && bytes[8..].iter().all(|b| b.is_ascii_digit())
}

pub fn clamp_window(
    start: &str,
    end: &str,
    earliest: &str,
    latest: &str,
) -> Result<(String, String), String> {
    for day in [start, end, earliest, latest] {
        if !valid_day(day) {
            return Err("invalid date".to_string());
        }
    }
    if start > end {
        return Err("start must not be after end".to_string());
    }
    if end < earliest || start > latest {
        return Err("range is outside window".to_string());
    }
    let clamped_start = if start < earliest { earliest } else { start };
    let clamped_end = if end > latest { latest } else { end };
    if clamped_start > clamped_end {
        return Err("range is empty after clamping".to_string());
    }
    Ok((clamped_start.to_string(), clamped_end.to_string()))
}
