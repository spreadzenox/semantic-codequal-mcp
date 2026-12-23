import unittest

from shopcart.pricing import apply_discounts


class PricingTests(unittest.TestCase):
    def test_existing_tiers(self):
        cart = [{"sku": "a", "unit_cents": 6000, "quantity": 2}]
        self.assertEqual(
            apply_discounts(cart),
            {"subtotal_cents": 12000, "discount_cents": 600, "total_cents": 11400},
        )

    def test_max_discount_cap(self):
        cart = [{"sku": "a", "unit_cents": 10000, "quantity": 3}]
        self.assertEqual(
            apply_discounts(cart, max_discount_cents=500),
            {"subtotal_cents": 30000, "discount_cents": 500, "total_cents": 29500},
        )
        self.assertEqual(
            apply_discounts(cart, max_discount_cents=5000),
            {"subtotal_cents": 30000, "discount_cents": 3000, "total_cents": 27000},
        )
        with self.assertRaises(ValueError):
            apply_discounts(cart, max_discount_cents=-1)


if __name__ == "__main__":
    unittest.main()
