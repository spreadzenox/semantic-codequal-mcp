Add `upload_key(folder, filename)` in `vault/uploads.py` for the upload vault.

Normalize both arguments with the vault's existing safe relative-path rules (trim, convert backslashes, reject absolute paths, reject `..` traversal, drop empty and `.` segments, allow only `[A-Za-z0-9._-]`, reject empty results). The filename must normalize to a single path segment without directories. Return `uploads/<clean folder>/<clean filename>`.

Export it from `vault` and keep existing tests passing.
