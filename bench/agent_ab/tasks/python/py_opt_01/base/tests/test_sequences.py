import unittest


class Tracked:
    eq_calls = 0

    def __init__(self, value):
        self.value = value

    def __hash__(self):
        return hash(self.value)

    def __eq__(self, other):
        type(self).eq_calls += 1
        return isinstance(other, Tracked) and self.value == other.value


from streamkit.sequences import unique_preserve_order


class UniqueOrderTests(unittest.TestCase):
    def test_correctness(self):
        self.assertEqual(unique_preserve_order([3, 1, 2, 1, 3]), [3, 1, 2])
        self.assertEqual(unique_preserve_order([]), [])

    def test_hash_based_dedupe_contract(self):
        items = [Tracked(i) for i in range(220)]
        Tracked.eq_calls = 0
        result = unique_preserve_order(items)
        self.assertEqual([item.value for item in result], list(range(220)))
        self.assertLessEqual(Tracked.eq_calls, 4 * len(items))


if __name__ == "__main__":
    unittest.main()
