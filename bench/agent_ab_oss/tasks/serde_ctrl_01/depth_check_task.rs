#[cfg(test)]
mod tests {
    use super::enter_depth;

    #[test]
    fn checks_depth() {
        assert_eq!(enter_depth(0, 3), Some(1));
        assert_eq!(enter_depth(3, 3), None);
        assert_eq!(enter_depth(usize::MAX, usize::MAX), None);
    }
}
