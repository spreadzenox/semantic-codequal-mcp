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


from opsmetrics.categories import count_by_category


class CountByCategoryTests(unittest.TestCase):
    def test_correctness(self):
        rows = [{"category": "a"}, {"category": "b"}, {"category": "a"}]
        self.assertEqual(count_by_category(rows), {"a": 2, "b": 1})

    def test_counting_contract(self):
        rows = [{"category": Tracked(i)} for i in range(160)]
        Tracked.eq_calls = 0
        result = count_by_category(rows)
        self.assertEqual(len(result), 160)
        self.assertLessEqual(Tracked.eq_calls, 4 * len(rows))


if __name__ == "__main__":
    unittest.main()
