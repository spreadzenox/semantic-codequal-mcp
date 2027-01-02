//! The user's own database, for what tests do not say: how many rows there
//! really are, and which indexes. Opened to read; no value is asked for.
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::process::Command;

const READ: &str = include_str!("base.py");

#[derive(Deserialize)]
pub struct Base {
    pub schema: String,
    rows: BTreeMap<String, u64>,
}

impl Base {
    pub fn open(path: &Path) -> io::Result<Base> {
        if !path.is_file() {
            return Err(io::Error::other(format!("no database at {}", path.display())));
        }
        let out = Command::new("python3").args(["-I", "-c", READ]).arg(path).output()?;
        if !out.status.success() {
            let said = String::from_utf8_lossy(&out.stderr);
            return Err(io::Error::other(format!("{} cannot be read: {}", path.display(), said.lines().last().unwrap_or("no answer"))));
        }
        let mut base: Base = serde_json::from_slice(&out.stdout)?;
        base.rows = base.rows.into_iter().map(|(t, n)| (t.to_ascii_lowercase(), n)).collect();
        Ok(base)
    }

    /// The largest table that these statements read, and its rows.
    pub fn asked<'a>(&self, statements: impl Iterator<Item = &'a str>) -> (u64, &'a str) {
        let table = |s: &'a str| Some(s.split_once(" FROM ")?.1.trim_start_matches('"').split(|c: char| !c.is_alphanumeric() && c != '_').next()?);
        statements.filter_map(|s| table(s).map(|t| (self.rows(t).unwrap_or(0), t))).max().unwrap_or((0, ""))
    }

    pub fn all(self) -> BTreeMap<String, u64> {
        self.rows
    }

    pub fn rows(&self, table: &str) -> Option<u64> {
        self.rows.get(&table.to_ascii_lowercase()).copied()
    }
}
