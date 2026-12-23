#[cfg(test)]
mod tests {
    use super::dedup_keys;

    #[test]
    fn preserves_order() {
        assert_eq!(dedup_keys(&["b", "a", "b", "c", "a"]), vec!["b", "a", "c"]);
    }
}
