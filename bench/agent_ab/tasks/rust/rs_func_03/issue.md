Implement `resolve_permissions_with_inheritance(defs, names)` in `src/roles.rs`.

Include direct permissions plus recursively inherited permissions from `Role.inherits`, return sorted unique permission names, and error on inheritance cycles. Existing `resolve_permissions` behavior must stay unchanged.
