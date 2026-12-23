`commonCodes` scans both arrays linearly for every code and will be slow on large pricing rule sets.

Optimize it to use hashed membership while returning unique codes from `left` that appear in `right`, preserving first-seen order from `left`. The test suite includes a scan-budget contract.
