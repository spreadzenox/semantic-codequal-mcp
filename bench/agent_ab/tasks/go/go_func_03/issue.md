Implement `ResolvePermissionsWithInheritance(defs, names)` in `permissions.go`.

It must include direct permissions plus recursively inherited permissions from `Role.Inherits`, returning sorted unique permission names, and return an error when an inheritance cycle is detected. Existing `ResolvePermissions` behavior must remain unchanged.
