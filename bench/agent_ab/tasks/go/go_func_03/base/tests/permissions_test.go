package permissionmap_test

import (
	"testing"

	app "example.com/permissionmap"
)

func TestExistingResolvePermissions(t *testing.T) {
	defs := []app.Role{
		{Name: "viewer", Permissions: []string{"read"}},
		{Name: "editor", Permissions: []string{"write"}, Inherits: []string{"viewer"}},
	}
	got := app.ResolvePermissions(defs, []string{"editor", "viewer"})
	if len(got) != 2 || got[0] != "read" || got[1] != "write" {
		t.Fatalf("unexpected permissions: %v", got)
	}
}

func TestResolvePermissionsWithInheritance(t *testing.T) {
	defs := []app.Role{
		{Name: "viewer", Permissions: []string{"read"}},
		{Name: "editor", Permissions: []string{"write"}, Inherits: []string{"viewer"}},
	}
	got, err := app.ResolvePermissionsWithInheritance(defs, []string{"editor"})
	if err != nil || len(got) != 2 || got[0] != "read" || got[1] != "write" {
		t.Fatalf("unexpected inherited permissions: %v err=%v", got, err)
	}
	cyclic := []app.Role{
		{Name: "a", Permissions: []string{"x"}, Inherits: []string{"b"}},
		{Name: "b", Permissions: []string{"y"}, Inherits: []string{"a"}},
	}
	if _, err := app.ResolvePermissionsWithInheritance(cyclic, []string{"a"}); err == nil {
		t.Fatal("expected cycle error")
	}
}
