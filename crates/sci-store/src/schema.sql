CREATE TABLE artifacts (
    digest TEXT PRIMARY KEY,
    key BLOB NOT NULL,
    payload BLOB NOT NULL
) WITHOUT ROWID;
CREATE TABLE snapshots (
    id TEXT PRIMARY KEY,
    revision TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE snapshot_files (
    snapshot TEXT NOT NULL REFERENCES snapshots(id),
    path TEXT NOT NULL,
    digest TEXT NOT NULL,
    PRIMARY KEY (snapshot, path)
) WITHOUT ROWID;
CREATE TABLE unit_nodes (
    snapshot TEXT NOT NULL,
    identity TEXT NOT NULL,
    path TEXT NOT NULL,
    code_digest TEXT NOT NULL,
    interface_digest TEXT NOT NULL,
    summary_digest TEXT NOT NULL,
    artifact TEXT NOT NULL REFERENCES artifacts(digest),
    PRIMARY KEY (snapshot, identity),
    FOREIGN KEY (snapshot, path) REFERENCES snapshot_files(snapshot, path)
) WITHOUT ROWID;
CREATE TABLE dep_edges (
    snapshot TEXT NOT NULL,
    source TEXT NOT NULL,
    target TEXT NOT NULL,
    record BLOB NOT NULL,
    PRIMARY KEY (snapshot, target, source, record),
    FOREIGN KEY (snapshot, source) REFERENCES unit_nodes(snapshot, identity)
) WITHOUT ROWID;
CREATE TABLE opaque_scopes (
    snapshot TEXT NOT NULL,
    unit TEXT NOT NULL,
    scope TEXT NOT NULL,
    record BLOB NOT NULL,
    PRIMARY KEY (snapshot, unit, scope),
    FOREIGN KEY (snapshot, unit) REFERENCES unit_nodes(snapshot, identity)
) WITHOUT ROWID;
CREATE TABLE active_snapshot (
    slot INTEGER PRIMARY KEY CHECK (slot = 1),
    snapshot TEXT NOT NULL REFERENCES snapshots(id)
);
