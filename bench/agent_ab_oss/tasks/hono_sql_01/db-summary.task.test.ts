import test from 'node:test'
import assert from 'node:assert/strict'
import { DatabaseSync } from 'node:sqlite'
import { listProjectTaskCounts } from './db-summary.ts'

test('project task counts', () => {
  const sqlite = new DatabaseSync(':memory:')
  sqlite.exec('CREATE TABLE projects (id INTEGER PRIMARY KEY, name TEXT NOT NULL); CREATE TABLE tasks (id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL, done INTEGER NOT NULL);')
  sqlite.exec("INSERT INTO projects VALUES (1, 'Alpha'), (2, 'Beta'); INSERT INTO tasks VALUES (1, 1, 0), (2, 1, 1);")
  const db = { query: (sql: string, params: unknown[] = []) => sqlite.prepare(sql).all(...params) }
  assert.deepEqual(listProjectTaskCounts(db), [
    { id: 1, name: 'Alpha', taskCount: 2 },
    { id: 2, name: 'Beta', taskCount: 0 },
  ])
})
