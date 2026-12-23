use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Role {
    pub name: String,
    pub permissions: Vec<String>,
    pub inherits: Vec<String>,
}

pub fn resolve_permissions(defs: &[Role], names: &[String]) -> Vec<String> {
    let mut by_name: HashMap<&str, &Role> = HashMap::new();
    for role in defs {
        by_name.insert(role.name.as_str(), role);
    }
    let mut granted: HashSet<String> = HashSet::new();
    for name in names {
        if let Some(role) = by_name.get(name.as_str()) {
            for permission in &role.permissions {
                granted.insert(permission.clone());
            }
        }
    }
    let mut result: Vec<String> = granted.into_iter().collect();
    result.sort();
    result
}

pub fn resolve_permissions_with_inheritance(
    defs: &[Role],
    names: &[String],
) -> Result<Vec<String>, String> {
    let _ = (defs, names);
    Err("inheritance resolution not implemented".to_string())
}
