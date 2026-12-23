def fail(cause):
    raise RuntimeError("error") from cause
