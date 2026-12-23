#[cfg(test)]
mod tests {
    use super::escape_control_preview;

    #[test]
    fn escapes_and_truncates() {
        assert_eq!(escape_control_preview("a\nb\tcdef", 5), "a?b?c");
        assert_eq!(escape_control_preview("ok", 10), "ok");
    }
}
