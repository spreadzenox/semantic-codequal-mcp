use app::identifiers::canonicalize_sku;
use app::variants::variant_code;

#[test]
fn existing_canonicalize_sku() {
    assert_eq!(canonicalize_sku("  Tee_Shirt / Large ").unwrap(), "TEE-SHIRT-LARGE");
    assert!(canonicalize_sku("   ").is_err());
}

#[test]
fn variant_code_uses_rules() {
    assert_eq!(variant_code(" Tee_Shirt ", " xl / tall ").unwrap(), "TEE-SHIRT-XL-TALL");
    assert_eq!(variant_code("mug-01", "300ml").unwrap(), "MUG-01-300ML");
    assert!(variant_code("", "m").is_err());
    assert!(variant_code("sku", "   ").is_err());
}
