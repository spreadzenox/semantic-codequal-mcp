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


from taxonomy.codes import common_codes


class CommonCodesTests(unittest.TestCase):
    def test_correctness(self):
        self.assertEqual(common_codes(["b", "a", "b", "c"], ["a", "c"]), ["a", "c"])
        self.assertEqual(common_codes([], ["a"]), [])

    def test_membership_contract(self):
        left = [Tracked(i) for i in range(180)]
        right = [Tracked(i) for i in range(180)]
        Tracked.eq_calls = 0
        result = common_codes(left, right)
        self.assertEqual([item.value for item in result], list(range(180)))
        self.assertLessEqual(Tracked.eq_calls, 6 * len(left))


if __name__ == "__main__":
    unittest.main()
