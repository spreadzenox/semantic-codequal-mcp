use app::{resolve_permissions, resolve_permissions_with_inheritance, Role};

fn roles() -> Vec<Role> {
    vec![
        Role { name: "viewer".to_string(), permissions: vec!["read".to_string()], inherits: vec![] },
        Role { name: "editor".to_string(), permissions: vec!["write".to_string()], inherits: vec!["viewer".to_string()] },
    ]
}

#[test]
fn existing_resolution() {
    let got = resolve_permissions(&roles(), &["editor".to_string(), "viewer".to_string()]);
    assert_eq!(got, vec!["read".to_string(), "write".to_string()]);
}

#[test]
fn inherited_resolution() {
    let got = resolve_permissions_with_inheritance(&roles(), &["editor".to_string()]).unwrap();
    assert_eq!(got, vec!["read".to_string(), "write".to_string()]);
    let cyclic = vec![
        Role { name: "a".to_string(), permissions: vec!["x".to_string()], inherits: vec!["b".to_string()] },
        Role { name: "b".to_string(), permissions: vec!["y".to_string()], inherits: vec!["a".to_string()] },
    ];
    assert!(resolve_permissions_with_inheritance(&cyclic, &["a".to_string()]).is_err());
}
