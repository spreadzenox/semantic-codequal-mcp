The open-ticket queue query in `supportdb/queue.py` scans the tickets table because no supporting index exists.

Optimize the query path so it uses an indexed search while keeping the existing public function signature and ordering/limit behavior. The plan and correctness tests in `tests/test_queue.py` must pass.
