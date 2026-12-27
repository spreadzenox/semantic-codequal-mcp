"""The counting rules, on cases small enough to check by eye: python3 evaluate_test.py"""

import evaluate as E

pair = dict(members=[["a.py", 10, 19], ["b.py", 1, 10]])
assert E.covers(pair, ["a.py", 10, 19], ["b.py", 1, 10])
assert E.covers(pair, ["b.py", 3, 12], ["a.py", 10, 29]), "either side first, half of each is enough"
assert not E.covers(pair, ["a.py", 10, 40], ["b.py", 1, 10]), "a third of a function is not the function"
assert not E.covers(dict(members=[["a.py", 1, 50], ["b.py", 1, 10]]), ["a.py", 1, 10], ["a.py", 20, 30]), "two functions in one place"
assert E.alike(["a.py", 1, 10], ["a.py", 1, 10]) and not E.alike(["a.py", 1, 10], ["b.py", 1, 10])
chain = [dict(members=[["a", 1, 9], ["b", 1, 9]]), dict(members=[["b", 1, 9], ["c", 1, 9]]), dict(members=[["d", 1, 9], ["e", 1, 9]])]
assert sorted(len(f) for f in E.families(chain)) == [1, 2], "pairs that share a place are one family"
known = {"t": [dict(places=[["a", 1, 10], ["b", 1, 10]], judge="first", verdict="merge")]}
assert E.verdict(known, "t", [["b", 1, 10], ["a", 2, 10]])["verdict"] == "merge"
assert E.verdict(known, "t", [["b", 1, 10], ["a", 30, 40]]) is None
low, high = E.interval([(str(i), i % 2 == 0) for i in range(40)])
assert low < 0.5 < high
print("ok")
