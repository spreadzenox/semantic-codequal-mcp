import unittest

from catalog import canonicalize_sku, variant_code


class CatalogVariantTests(unittest.TestCase):
    def test_existing_sku_rules(self):
        self.assertEqual(canonicalize_sku("  Tee_Shirt / Large "), "TEE-SHIRT-LARGE")
        self.assertEqual(canonicalize_sku("a//b--c"), "A-B-C")
        with self.assertRaises(ValueError):
            canonicalize_sku("   ")

    def test_variant_code_uses_canonical_rules(self):
        self.assertEqual(variant_code(" Tee_Shirt ", " xl / tall "), "TEE-SHIRT-XL-TALL")
        self.assertEqual(variant_code("mug-01", "300ml"), "MUG-01-300ML")
        with self.assertRaises(ValueError):
            variant_code("", "m")
        with self.assertRaises(ValueError):
            variant_code("sku", "   ")
        with self.assertRaises(ValueError):
            variant_code(123, "m")


if __name__ == "__main__":
    unittest.main()
