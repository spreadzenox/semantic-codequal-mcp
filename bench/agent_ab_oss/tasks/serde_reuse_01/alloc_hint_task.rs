#[cfg(test)]
mod tests {
    use super::safe_vec_capacity;

    #[test]
    fn caps_correctly() {
        assert_eq!(safe_vec_capacity::<()>(Some(100)), 0);
        assert_eq!(safe_vec_capacity::<u64>(None), 0);
        assert_eq!(safe_vec_capacity::<u64>(Some(16)), 16);
        assert_eq!(safe_vec_capacity::<u64>(Some(usize::MAX)), (1024 * 1024) / 8);
    }
}
