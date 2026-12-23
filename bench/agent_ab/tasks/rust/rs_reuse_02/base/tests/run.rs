use app::money::parse_cents;
use app::refunds::parse_refund_cents;

#[test]
fn existing_parse_cents() {
    assert_eq!(parse_cents(" 1,234.5 ").unwrap(), 123450);
    assert!(parse_cents("1.234").is_err());
}

#[test]
fn refund_parse() {
    assert_eq!(parse_refund_cents("-12.50").unwrap(), -1250);
    assert_eq!(parse_refund_cents("12.50").unwrap(), -1250);
    assert_eq!(parse_refund_cents("0").unwrap(), 0);
    assert!(parse_refund_cents("abc").is_err());
}
