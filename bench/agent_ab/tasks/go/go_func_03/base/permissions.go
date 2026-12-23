package permissionmap

import "sort"

type Role struct {
	Name        string
	Permissions []string
	Inherits    []string
}

// ResolvePermissions resolves direct permissions for the requested role names.
func ResolvePermissions(defs []Role, names []string) []string {
	byName := make(map[string]Role, len(defs))
	for _, role := range defs {
		byName[role.Name] = role
	}
	granted := make(map[string]bool)
	for _, name := range names {
		role, ok := byName[name]
		if !ok {
			continue
		}
		for _, permission := range role.Permissions {
			granted[permission] = true
		}
	}
	result := make([]string, 0, len(granted))
	for permission := range granted {
		result = append(result, permission)
	}
	sort.Strings(result)
	return result
}

func ResolvePermissionsWithInheritance(defs []Role, names []string) ([]string, error) {
	return nil, nil
}
