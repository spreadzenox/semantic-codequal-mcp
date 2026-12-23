Add `src/helper/db-summary.ts` exporting `listProjectTaskCounts(db: { query: (sql: string, params?: unknown[]) => any[] }): Array<{ id: number; name: string; taskCount: number }>`.

Schema:
- `projects(id INTEGER PRIMARY KEY, name TEXT NOT NULL)`
- `tasks(id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL, done INTEGER NOT NULL)`

Requirements:
- Return one entry per project ordered by `projects.id ASC` with `taskCount` equal to the total rows in `tasks` matching `project_id` (0 if none).
- Use `db.query(sql, params)` to query the database.
- Keep the change minimal and scoped to `src/helper/db-summary.ts`.
