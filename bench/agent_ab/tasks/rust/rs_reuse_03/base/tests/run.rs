use app::slug::slugify;
use app::tags::tag_slug;

#[test]
fn existing_slugify() {
    assert_eq!(slugify("  Hello, World!  ").unwrap(), "hello-world");
    assert!(slugify("  ").is_err());
}

#[test]
fn tag_slug_rules() {
    assert_eq!(tag_slug("  Winter Sale 2024 ").unwrap(), "tag-winter-sale-2024");
    assert!(tag_slug("!!!").is_err());
}
