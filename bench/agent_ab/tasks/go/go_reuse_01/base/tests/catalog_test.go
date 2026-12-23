package catalog_test

import (
	"testing"

	app "example.com/catalog"
)

func TestExistingCanonicalizeSKU(t *testing.T) {
	got, err := app.CanonicalizeSKU("  Tee_Shirt / Large ")
	if err != nil || got != "TEE-SHIRT-LARGE" {
		t.Fatalf("unexpected sku: %q err=%v", got, err)
	}
	if _, err := app.CanonicalizeSKU("   "); err == nil {
		t.Fatal("expected empty sku error")
	}
}

func TestVariantCode(t *testing.T) {
	got, err := app.VariantCode(" Tee_Shirt ", " xl / tall ")
	if err != nil || got != "TEE-SHIRT-XL-TALL" {
		t.Fatalf("unexpected variant: %q err=%v", got, err)
	}
	if _, err := app.VariantCode("", "m"); err == nil {
		t.Fatal("expected invalid base error")
	}
	if _, err := app.VariantCode("sku", "  "); err == nil {
		t.Fatal("expected invalid size error")
	}
}
