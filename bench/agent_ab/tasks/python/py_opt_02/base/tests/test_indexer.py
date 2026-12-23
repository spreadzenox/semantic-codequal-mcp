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


from contactbook.indexer import index_by_key


class IndexByKeyTests(unittest.TestCase):
    def test_correctness(self):
        rows = [{"key": "a", "v": 1}, {"key": "b", "v": 2}, {"key": "a", "v": 3}]
        indexed = index_by_key(rows)
        self.assertEqual(indexed["a"]["v"], 3)
        self.assertEqual(indexed["b"]["v"], 2)

    def test_index_contract_uses_hashed_lookup(self):
        keys = [Tracked(i) for i in range(160)]
        rows = [{"key": key, "value": key.value} for key in keys]
        Tracked.eq_calls = 0
        indexed = index_by_key(rows)
        self.assertEqual(len(indexed), len(rows))
        self.assertLessEqual(Tracked.eq_calls, 4 * len(rows))


if __name__ == "__main__":
    unittest.main()
