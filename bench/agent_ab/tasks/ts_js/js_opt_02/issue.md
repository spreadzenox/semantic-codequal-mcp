`indexById` scans the full rows array with `find` for every row, which is quadratic on larger exports.

Replace it with a single-pass object/map build that keeps the last row for duplicate IDs. The test suite includes a scan-budget contract.
