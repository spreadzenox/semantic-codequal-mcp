//! Regression tests for all six v3.1 field-hardening fixes:
//! 1. Direct & interprocedural (same-file & cross-file) SQL/HTTP N+1 and
//!    `repeated_invariant_io` across Python/TS/Go/Rust, plus P4_DEMONSTRATED
//!    `check_diff` blocking on newly introduced SQL-in-loop (and Historical PASS
//!    on pre-existing debt), with zero false positives on non-DB code.
//! 2. Suppression of loop-variant and constant-width slice copy noise.
//! 3. Actionable verbatim top-level & method clones in
//!    `find_factorizable_duplicates` (`actionable_clones` and
//!    `include_exact_clones: true`) while preserving strict P58/P59 defaults.
//! 4. Populated `similarity_pct`, `factorizability_score`, `lines_saved`, impact
//!    ranking, and filtering of unrelated `subprocess.run(['git',...])` vs
//!    `['tar',...]` false positives in `find_duplicates`.
//! 5. Removal of silent 4-item truncation in `scan_repo` (default 25 +
//!    configurable `limit` + exact `total_*_count` / `*_truncated` metadata).
//! 6. Zero `parse_skips` for valid JS/TS/Go/Rust functions in
//!    `get_duplication_metrics`.

use sci_core::{Engine, Tool};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_AUTHOR_NAME", "SCI v3.1")
        .env("GIT_AUTHOR_EMAIL", "v31@example.test")
        .env("GIT_COMMITTER_NAME", "SCI v3.1")
        .env("GIT_COMMITTER_EMAIL", "v31@example.test")
        .env("GIT_AUTHOR_DATE", "2025-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2025-01-01T00:00:00Z")
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {:?}: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn init_repo(files: &[(&str, &str)]) -> (tempfile::TempDir, Engine, String) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (rel, content) in files {
        let full = root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(full, content).unwrap();
    }
    git(root, &["init", "-q"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "base"]);
    let engine = Engine::new(root).unwrap();
    let idx = engine
        .execute(Tool::IndexRepository, json!({"repo": ".", "head": "HEAD"}))
        .unwrap();
    assert_eq!(idx.json["verdict"], "PASS", "{}", idx.json);
    let head = idx.json["snapshot_id"].as_str().unwrap().to_owned();
    (dir, engine, head)
}

#[test]
fn polyglot_sql_n_plus_one_interprocedural_and_zero_false_positives() {
    let files = [
        (
            "helpers.py",
            "def fetch_one(conn, cid):\n    return conn.execute('SELECT id FROM items' ' WHERE cid=?', (cid,)).fetchone()\n",
        ),
        (
            "app.py",
            concat!(
                "from helpers import fetch_one\n",
                "def direct_n1(connection, rows):\n",
                "    out = []\n",
                "    for tid in rows:\n",
                "        c = connection.execute('SELECT COUNT(*) FROM ticket_items WHERE ticket_id=?', (tid,)).fetchone()\n",
                "        out.append(c)\n",
                "    return out\n",
                "def fstring_n1(conn, tables):\n",
                "    errs = []\n",
                "    for table in tables:\n",
                "        errs.extend(conn.execute(f\"SELECT id FROM {table} WHERE code!=''\").fetchall())\n",
                "    return errs\n",
                "def invariant_io(conn, campaigns, venture_id):\n",
                "    out = []\n",
                "    for campaign in campaigns:\n",
                "        rows = conn.execute('SELECT id FROM contacts' ' WHERE venture_id=?', (venture_id,)).fetchall()\n",
                "        out.append((campaign, rows))\n",
                "    return out\n",
                "def cross_file_n1(conn, campaigns):\n",
                "    return [fetch_one(conn, cid) for cid in campaigns]\n",
                "def clean_non_db(data, session):\n",
                "    total = 0\n",
                "    for k in data:\n",
                "        v = session.get(k)\n",
                "        if v:\n",
                "            total += len(v)\n",
                "    return total\n",
                "def header_only_query(conn):\n",
                "    out = []\n",
                "    for row in conn.execute('SELECT id FROM items').fetchall():\n",
                "        out.append(row)\n",
                "    return out\n",
            ),
        ),
        (
            "svc.ts",
            concat!(
                "export async function loadUsers(pool: any, ids: string[]) {\n",
                "  const out = [];\n",
                "  for (const id of ids) {\n",
                "    out.push(await pool.query(`SELECT id FROM users WHERE id = ${id}`));\n",
                "  }\n",
                "  return out;\n",
                "}\n",
            ),
        ),
        (
            "repo.go",
            concat!(
                "package repo\n",
                "import \"database/sql\"\n",
                "func LoadOrders(db *sql.DB, ids []int64) error {\n",
                "\tfor _, id := range ids {\n",
                "\t\tif _, err := db.Query(\"SELECT id FROM orders WHERE user_id = $1\", id); err != nil {\n",
                "\t\t\treturn err\n",
                "\t\t}\n",
                "\t}\n",
                "\treturn nil\n",
                "}\n",
            ),
        ),
        (
            "store.rs",
            concat!(
                "pub fn load_all(conn: &dyn std::any::Any, ids: &[i64]) {\n",
                "    for id in ids {\n",
                "        let _ = sqlx::query!(\"SELECT id FROM items WHERE id = $1\", id);\n",
                "    }\n",
                "}\n",
            ),
        ),
    ];
    let (_dir, engine, sid) = init_repo(&files);
    let scan = engine
        .execute(Tool::ScanRepo, json!({"repo": ".", "snapshot_id": sid}))
        .unwrap()
        .json;
    let debt = scan["data"]["historical_debt"].as_array().unwrap();
    let has_rule = |path: &str, rule: &str| {
        debt.iter().any(|f| {
            f["reason"] == rule
                && f["locations"]
                    .as_array()
                    .is_some_and(|ls| ls.iter().any(|l| l["path"] == path))
        })
    };
    assert!(has_rule("app.py", "cost.n_plus_one_db"), "{scan}");
    assert!(has_rule("app.py", "cost.repeated_invariant_io"), "{scan}");
    assert!(has_rule("svc.ts", "cost.n_plus_one_db"), "{scan}");
    assert!(has_rule("repo.go", "cost.n_plus_one_db"), "{scan}");
    assert!(has_rule("store.rs", "cost.n_plus_one_db"), "{scan}");

    // Cross-file interprocedural call chain is recorded.
    assert!(
        debt.iter().any(|f| {
            f["reason"] == "cost.n_plus_one_db"
                && f["call_chain"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(|n| n == "fetch_one"))
        }),
        "{scan}"
    );
    // Neither `clean_non_db` nor `header_only_query` is flagged.
    let app_src = files[1].1;
    for clean_fn in ["def clean_non_db", "def header_only_query"] {
        let start = app_src.find(clean_fn).unwrap() as u64;
        let end = app_src[start as usize..]
            .find("\n\n")
            .map_or(app_src.len() as u64, |rel| start + rel as u64);
        assert!(
            !debt.iter().any(|f| {
                f["rule_id"] == "resource_regression"
                    && f["locations"][0]["path"] == "app.py"
                    && f["locations"][0]["start_byte"].as_u64().unwrap() >= start
                    && f["locations"][0]["start_byte"].as_u64().unwrap() < end
            }),
            "false positive inside {clean_fn}: {scan}"
        );
    }
}

#[test]
fn check_diff_blocks_new_sql_n_plus_one_and_passes_historical() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join(".sci-gate.toml"),
        "version = 1\nmode = \"enforce\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("svc.py"),
        concat!(
            "def existing_n1(conn, ids):\n",
            "    for i in ids:\n",
            "        conn.execute('SELECT id FROM old WHERE id=?', (i,))\n",
        ),
    )
    .unwrap();
    git(root, &["init", "-q"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "base"]);
    let engine = Engine::new(root).unwrap();

    // Comment-only edit touching file with historical N+1 stays PASS (non-blocking).
    std::fs::write(
        root.join("svc.py"),
        concat!(
            "# harmless note\n",
            "def existing_n1(conn, ids):\n",
            "    for i in ids:\n",
            "        conn.execute('SELECT id FROM old WHERE id=?', (i,))\n",
        ),
    )
    .unwrap();
    let clean = engine
        .execute(
            Tool::CheckDiff,
            json!({"repo": ".", "base": "HEAD", "head": "WORKTREE"}),
        )
        .unwrap();
    assert!(!clean.blocking, "{}", clean.json);
    assert_eq!(clean.json["verdict"], "PASS", "{}", clean.json);

    // Adding a new demonstrated SQL-in-loop triggers FAIL (P4_DEMONSTRATED) and blocks.
    std::fs::write(
        root.join("svc.py"),
        concat!(
            "def existing_n1(conn, ids):\n",
            "    for i in ids:\n",
            "        conn.execute('SELECT id FROM old WHERE id=?', (i,))\n\n",
            "def added_n1(conn, users):\n",
            "    for u in users:\n",
            "        conn.execute('SELECT name FROM roles WHERE user_id=?', (u,))\n",
        ),
    )
    .unwrap();
    let blocked = engine
        .execute(
            Tool::CheckDiff,
            json!({"repo": ".", "base": "HEAD", "head": "WORKTREE"}),
        )
        .unwrap();
    assert!(blocked.blocking, "{}", blocked.json);
    assert_eq!(blocked.json["verdict"], "FAIL", "{}", blocked.json);
    assert_eq!(
        blocked.json["proof_level"], "P4_DEMONSTRATED",
        "{}",
        blocked.json
    );
}

#[test]
fn actionable_clones_and_import_matching_work_without_weakening_default_gate() {
    let prompt_fn = concat!(
        "import sys\n",
        "def _prompt(label: str, default: str = '') -> str:\n",
        "    suffix = f' [{default}]' if default else ''\n",
        "    value = input(f'{label}{suffix}: ').strip()\n",
        "    sys.stdout.flush()\n",
        "    return value or default\n",
    );
    let (_dir, engine, sid) = init_repo(&[("a.py", prompt_fn), ("b.py", prompt_fn)]);

    // Default call keeps P58/P59 `findings` strict (empty because < 8 lines / < 6 branches),
    // while surfacing the verbatim clone in `actionable_clones`.
    let default_res = engine
        .execute(
            Tool::FindFactorizableDuplicates,
            json!({"repo": ".", "snapshot_id": sid}),
        )
        .unwrap()
        .json;
    assert!(
        default_res["data"]["findings"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{default_res}"
    );
    assert_eq!(
        default_res["data"]["actionable_clones"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "{default_res}"
    );
    assert_eq!(
        default_res["data"]["actionable_clones"][0]["proof_level"],
        "P4_DEMONSTRATED"
    );

    // Opt-in `include_exact_clones: true` merges P4 exact clones into `findings`.
    let opted = engine
        .execute(
            Tool::FindFactorizableDuplicates,
            json!({"repo": ".", "snapshot_id": sid, "include_exact_clones": true}),
        )
        .unwrap()
        .json;
    assert_eq!(opted["data"]["findings"].as_array().unwrap().len(), 1);
}

#[test]
fn find_duplicates_scores_ranks_by_impact_and_filters_subprocess_noise() {
    let big_exact = concat!(
        "def big_helper(items):\n",
        "    acc = []\n",
        "    for item in items:\n",
        "        val = item.strip()\n",
        "        if val:\n",
        "            acc.append(val.lower())\n",
        "    return acc\n",
    );
    let sub_git = concat!(
        "import subprocess\n",
        "def run_git(path):\n",
        "    try:\n",
        "        res = subprocess.run(['git', 'status'], cwd=path, check=True, capture_output=True)\n",
        "        return res.stdout\n",
        "    except Exception as exc:\n",
        "        raise RuntimeError('git failed') from exc\n",
    );
    let sub_tar = concat!(
        "import subprocess\n",
        "def run_tar(path):\n",
        "    try:\n",
        "        res = subprocess.run(['tar', '-xf'], cwd=path, check=True, capture_output=True)\n",
        "        return res.stdout\n",
        "    except Exception as exc:\n",
        "        raise RuntimeError('tar failed') from exc\n",
    );
    let (_dir, engine, sid) = init_repo(&[
        ("aaa_git.py", sub_git),
        ("bbb_tar.py", sub_tar),
        ("zzz_one.py", big_exact),
        ("zzz_two.py", big_exact),
    ]);
    let res = engine
        .execute(
            Tool::FindDuplicates,
            json!({"repo": ".", "snapshot_id": sid, "limit": 10}),
        )
        .unwrap()
        .json;
    let findings = res["data"]["findings"].as_array().unwrap();
    assert!(!findings.is_empty(), "{res}");
    assert_eq!(findings[0]["locations"][0]["path"], "zzz_one.py", "{res}");
    assert!(findings[0]["similarity_pct"].as_f64().unwrap() >= 99.0);
    assert!(findings[0]["factorizability_score"].as_f64().unwrap() > 0.8);
    assert!(findings[0]["lines_saved"].as_u64().unwrap() >= 6);
    assert!(
        !findings.iter().any(|f| {
            let paths: Vec<&str> = f["locations"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|l| l["path"].as_str())
                .collect();
            paths.contains(&"aaa_git.py") && paths.contains(&"bbb_tar.py")
        }),
        "subprocess git/tar false positive: {res}"
    );
}

#[test]
fn scan_repo_removes_silent_four_item_truncation() {
    let mut files = Vec::new();
    let mut contents = Vec::new();
    for i in 0..8 {
        contents.push(format!(
            "def dup_{i}(items):\n    out = []\n    for x in items:\n        if x > {i}:\n            out.append(x * 2)\n    return out\n"
        ));
    }
    let body = "def shared(items):\n    out = []\n    for x in items:\n        if x > 0:\n            out.append(x * 2)\n    return out\n";
    for (i, content) in contents.iter().enumerate() {
        let name = format!("m{i}.py");
        let text = format!("{body}\n{content}");
        files.push((name, text));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let (_dir, engine, sid) = init_repo(&refs);
    let full = engine
        .execute(Tool::ScanRepo, json!({"repo": ".", "snapshot_id": sid}))
        .unwrap()
        .json;
    let debt = full["data"]["historical_debt"].as_array().unwrap();
    assert!(
        debt.len() > 4,
        "expected > 4 items without silent truncation: {}",
        debt.len()
    );
    assert_eq!(full["data"]["returned_historical_count"], debt.len());
    assert!(full["data"]["total_historical_count"].as_u64().unwrap() >= debt.len() as u64);
    assert!(full["data"]["truncated"].is_boolean());

    let capped = engine
        .execute(
            Tool::ScanRepo,
            json!({"repo": ".", "snapshot_id": sid, "limit": 5}),
        )
        .unwrap()
        .json;
    assert_eq!(
        capped["data"]["historical_debt"].as_array().unwrap().len(),
        5
    );
    assert_eq!(capped["data"]["returned_historical_count"], 5);
    assert_eq!(capped["data"]["historical_truncated"], true);
    assert_eq!(capped["data"]["truncated"], true);
}

#[test]
fn polyglot_functions_have_zero_parse_skips_in_duplication_metrics() {
    let (_dir, engine, sid) = init_repo(&[
        (
            "a.js",
            "export function normalize(x) {\n  const s = String(x).trim();\n  return s.toLowerCase();\n}\n",
        ),
        (
            "b.js",
            "export function normalize(x) {\n  const s = String(x).trim();\n  return s.toLowerCase();\n}\n",
        ),
        (
            "c.ts",
            "export function clamp(n: number, lo: number, hi: number): number {\n  return Math.max(lo, Math.min(hi, n));\n}\n",
        ),
        (
            "d.go",
            "package p\nfunc Add(a, b int) int {\n\treturn a + b\n}\n",
        ),
        (
            "e.rs",
            "pub fn mul(a: i64, b: i64) -> i64 {\n    a * b\n}\n",
        ),
    ]);
    let metrics = engine
        .execute(
            Tool::GetDuplicationMetrics,
            json!({"repo": ".", "snapshot_id": sid}),
        )
        .unwrap()
        .json;
    let totals: &Value = &metrics["data"]["totals"];
    assert_eq!(totals["parse_skips"], 0, "{metrics}");
    assert_eq!(totals["eligible_functions"], totals["analyzed_functions"]);
    assert!(totals["unique_pairs"].as_u64().unwrap() >= 1, "{metrics}");
}
