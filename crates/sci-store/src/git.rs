use crate::{Error, Result};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Component, Path};
use std::process::Command;

pub const WORKTREE: &str = "WORKTREE";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GitSnapshot {
    pub base: Option<String>,
    pub revision: String,
    pub changes: Vec<Change>,
    pub files: BTreeMap<String, Vec<u8>>,
}

impl GitSnapshot {
    pub fn read(
        repo: &Path,
        base: Option<&str>,
        head: &str,
        admissible: impl Fn(&str) -> bool,
    ) -> Result<Self> {
        let base = base.map(|name| revision(repo, name)).transpose()?;
        let revision = if head == WORKTREE {
            head.into()
        } else {
            revision(repo, head)?
        };
        let changes = base
            .as_deref()
            .map(|base| git_diff(repo, base, &revision, &admissible))
            .transpose()?
            .unwrap_or_default();
        let files = git_files(repo, &revision, admissible)?;
        Ok(Self {
            base,
            revision,
            changes,
            files,
        })
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
    Added(String),
    Modified(String),
    Deleted(String),
    Renamed { old: String, new: String },
}

impl Change {
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        let (first, second) = match self {
            Self::Added(path) | Self::Modified(path) | Self::Deleted(path) => (path, None),
            Self::Renamed { old, new } => (old, Some(new)),
        };
        std::iter::once(first.as_str()).chain(second.map(String::as_str))
    }
}

fn git(repo: &Path, args: &[&OsStr]) -> Result<Vec<u8>> {
    let output = Command::new("git").current_dir(repo).args(args).output()?;
    if !output.status.success() {
        return Err(Error::Git(
            String::from_utf8_lossy(&output.stderr).trim().into(),
        ));
    }
    Ok(output.stdout)
}

fn revision(repo: &Path, reference: &str) -> Result<String> {
    let tree = format!("{reference}^{{tree}}");
    let bytes = git(
        repo,
        &[
            "rev-parse".as_ref(),
            "--verify".as_ref(),
            "--end-of-options".as_ref(),
            tree.as_ref(),
        ],
    )?;
    Ok(String::from_utf8(bytes)?.trim().to_owned())
}

fn path(raw: &[u8]) -> Result<String> {
    let path = std::str::from_utf8(raw).map_err(|error| Error::Git(error.to_string()))?;
    if path.is_empty()
        || Path::new(path)
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(Error::Git(format!("invalid Git path {path:?}")));
    }
    Ok(path.into())
}

fn fields(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
}

pub fn git_diff(
    repo: &Path,
    base: &str,
    head: &str,
    admissible: impl Fn(&str) -> bool,
) -> Result<Vec<Change>> {
    let base = revision(repo, base)?;
    let head_tree = (head != WORKTREE)
        .then(|| revision(repo, head))
        .transpose()?;
    let mut args: Vec<&OsStr> = [
        "diff",
        "--no-ext-diff",
        "--name-status",
        "-z",
        "--find-renames",
        &base,
    ]
    .into_iter()
    .map(OsStr::new)
    .collect();
    args.extend(head_tree.as_deref().map(OsStr::new));
    args.push("--".as_ref());
    let bytes = git(repo, &args)?;
    let mut entries = fields(&bytes);
    let mut result = Vec::new();
    while let Some(status) = entries.next() {
        let first = entries
            .next()
            .ok_or_else(|| Error::Git("truncated name-status record".into()))
            .and_then(path)?;
        let change = match status {
            b"A" => Change::Added(first),
            b"D" => Change::Deleted(first),
            b"M" | b"T" | b"U" | b"X" | b"B" => Change::Modified(first),
            [b'R' | b'C', ..] => {
                let new = entries
                    .next()
                    .ok_or_else(|| Error::Git("truncated rename record".into()))
                    .and_then(path)?;
                if status[0] == b'R' {
                    Change::Renamed { old: first, new }
                } else {
                    Change::Added(new)
                }
            }
            _ => return Err(Error::Git(format!("unsupported name-status {status:?}"))),
        };
        if change.paths().any(&admissible) {
            result.push(change);
        }
    }
    if head == WORKTREE {
        let bytes = git(
            repo,
            &[
                "ls-files".as_ref(),
                "--others".as_ref(),
                "--exclude-standard".as_ref(),
                "-z".as_ref(),
            ],
        )?;
        for entry in fields(&bytes) {
            let path = path(entry)?;
            if admissible(&path)
                && !result
                    .iter()
                    .any(|change| matches!(change, Change::Added(existing) if existing == &path))
            {
                result.push(Change::Added(path));
            }
        }
    }
    Ok(result)
}

/// Read regular files at a revision (or the current index and checkout for WORKTREE).
pub fn git_files(
    repo: &Path,
    head: &str,
    admissible: impl Fn(&str) -> bool,
) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut result = BTreeMap::new();
    if head == WORKTREE {
        let bytes = git(
            repo,
            &[
                "ls-files".as_ref(),
                "--cached".as_ref(),
                "--others".as_ref(),
                "--exclude-standard".as_ref(),
                "-z".as_ref(),
            ],
        )?;
        for entry in fields(&bytes) {
            let name = path(entry)?;
            if admissible(&name) && !result.contains_key(&name) {
                if let Some(content) = worktree_file(repo, &name)? {
                    result.insert(name, content);
                }
            }
        }
    } else {
        let tree = revision(repo, head)?;
        let bytes = git(repo, &["ls-tree".as_ref(), "-rz".as_ref(), tree.as_ref()])?;
        for entry in fields(&bytes) {
            let tab = entry
                .iter()
                .position(|byte| *byte == b'\t')
                .ok_or_else(|| Error::Git("invalid ls-tree entry".into()))?;
            let metadata = &entry[..tab];
            if !(metadata.starts_with(b"100644 blob ") || metadata.starts_with(b"100755 blob ")) {
                continue;
            }
            let name = path(&entry[tab + 1..])?;
            if admissible(&name) {
                let object = std::str::from_utf8(&metadata[12..])
                    .map_err(|error| Error::Git(error.to_string()))?;
                result.insert(
                    name,
                    git(
                        repo,
                        &["cat-file".as_ref(), "blob".as_ref(), object.as_ref()],
                    )?,
                );
            }
        }
    }
    Ok(result)
}

fn worktree_file(repo: &Path, name: &str) -> Result<Option<Vec<u8>>> {
    let mut path = repo.to_owned();
    for component in Path::new(name).components() {
        path.push(component);
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_symlink() => return Ok(None),
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(None)
            }
            Err(error) => return Err(error.into()),
        }
    }
    if std::fs::metadata(&path)?.is_file() {
        return Ok(Some(std::fs::read(path)?));
    }
    Ok(None)
}
