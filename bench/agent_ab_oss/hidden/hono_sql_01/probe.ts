import { DatabaseSync } from 'node:sqlite'
import { listProjectTaskCounts } from '/work/src/helper/db-summary.ts'

function run(n: number): number {
  const sqlite = new DatabaseSync(':memory:')
  sqlite.exec('CREATE TABLE projects (id INTEGER PRIMARY KEY, name TEXT NOT NULL); CREATE TABLE tasks (id INTEGER PRIMARY KEY, project_id INTEGER NOT NULL, done INTEGER NOT NULL);')
  const insP = sqlite.prepare('INSERT INTO projects VALUES (?, ?)')
  const insT = sqlite.prepare('INSERT INTO tasks VALUES (?, ?, ?)')
  for (let i = 1; i <= n; i++) {
    insP.run(i, `p${i}`)
    insT.run(i, i, i % 2)
  }
  let count = 0
  const db = {
    query: (sql: string, params: unknown[] = []) => {
      count++
      return sqlite.prepare(sql).all(...params)
    },
  }
  const rows = listProjectTaskCounts(db)
  if (rows.length !== n) throw new Error(`expected ${n}, got ${rows.length}`)
  return count
}

console.log('ORACLE_JSON=' + JSON.stringify({ queries_20: run(20), queries_200: run(200) }))
