import unittest

from warehouse.allocation import allocate_stock


class AllocationTests(unittest.TestCase):
    def test_existing_fifo(self):
        orders = [{"order_id": "a", "qty": 3}, {"order_id": "b", "qty": 4}]
        self.assertEqual(
            allocate_stock(orders, 5),
            {"allocations": {"a": 3, "b": 2}, "shortfall": 2},
        )

    def test_min_fill_skips_small_grants(self):
        orders = [
            {"order_id": "a", "qty": 3},
            {"order_id": "b", "qty": 4},
            {"order_id": "c", "qty": 2},
        ]
        self.assertEqual(
            allocate_stock(orders, 5, min_fill=3),
            {"allocations": {"a": 3, "b": 0, "c": 0}, "shortfall": 6},
        )
        self.assertEqual(
            allocate_stock([{"order_id": "a", "qty": 2}], 2, min_fill=2),
            {"allocations": {"a": 2}, "shortfall": 0},
        )
        with self.assertRaises(ValueError):
            allocate_stock(orders, 5, min_fill=0)


if __name__ == "__main__":
    unittest.main()
