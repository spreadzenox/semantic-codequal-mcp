package textutil_test

import (
	"testing"

	app "example.com/textutil"
)

func TestExistingSlugify(t *testing.T) {
	got, err := app.Slugify("  Hello, World!  ")
	if err != nil || got != "hello-world" {
		t.Fatalf("unexpected slug: %q err=%v", got, err)
	}
	if _, err := app.Slugify("  "); err == nil {
		t.Fatal("expected empty error")
	}
}

func TestTagSlug(t *testing.T) {
	got, err := app.TagSlug("  Winter Sale 2024 ")
	if err != nil || got != "tag-winter-sale-2024" {
		t.Fatalf("unexpected tag slug: %q err=%v", got, err)
	}
	if _, err := app.TagSlug("!!!"); err == nil {
		t.Fatal("expected unusable input error")
	}
}
