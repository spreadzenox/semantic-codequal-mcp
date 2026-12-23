use crate::{digest, Deadline, Error, Result};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub(crate) const WORKTREE: &str = sci_store::WORKTREE;
/// Pseudo-revision of the frozen Git index (staged content). Like
/// [`WORKTREE`], it is content-addressed and never resolved as a Git ref.
pub(crate) const INDEX: &str = "INDEX";
const GITLINK_MODE: &str = "160000";
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_SNAPSHOT_BYTES: usize = 64 * 1024 * 1024;

pub(crate) fn validate_path(path: &str) -> Result<()> {
    if path.is_empty()
        || path.contains(['\\', '\0'])
        || path
            .split('/')
            .any(|part| matches!(part, "" | "." | "..") || part.eq_ignore_ascii_case(".git"))
    {
        return Err(Error::invalid(format!(
            "invalid repository-relative path {path:?}"
        )));
    }
    Ok(())
}

pub(crate) fn under(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

pub(crate) struct Repo {
    pub root: PathBuf,
    worktree: File,
}

impl Repo {
    pub fn open(root: &Path) -> Result<Self> {
        let worktree = File::open(root)?;
        Ok(Self {
            root: root.into(),
            worktree,
        })
    }

    pub fn git_dir(&self, deadline: &Deadline) -> Result<PathBuf> {
        let top = self.git(&["rev-parse", "--show-toplevel"], deadline)?;
        let top = Path::new(utf8(&top)?.trim_end_matches('\n')).canonicalize()?;
        if top != self.root {
            return Err(Error::invalid(
                "the authorized directory must be a Git repository root",
            ));
        }
        let git_dir = self.git(&["rev-parse", "--absolute-git-dir"], deadline)?;
        Ok(Path::new(utf8(&git_dir)?.trim_end_matches('\n')).canonicalize()?)
    }

    pub fn pin(&self, reference: &str, deadline: &Deadline) -> Result<String> {
        if reference == WORKTREE {
            return Ok(WORKTREE.into());
        }
        let commit = format!("{reference}^{{commit}}");
        let commit = self.git(
            &["rev-parse", "--verify", "--end-of-options", &commit],
            deadline,
        )?;
        Ok(utf8(&commit)?.trim().to_owned())
    }

    pub fn policy_bytes(&self, revision: &str, deadline: &Deadline) -> Result<Option<Vec<u8>>> {
        let path = crate::policy::POLICY_FILE;
        if revision == WORKTREE {
            return self.read_worktree(path);
        }
        let objects = self.tree(revision, Some(path), deadline, |name| name == path)?;
        Ok(self.blobs(&objects, deadline)?.remove(path))
    }

    pub fn capture(
        &self,
        revision: String,
        deadline: &Deadline,
        selects: impl Fn(&str) -> bool,
    ) -> Result<Frozen> {
        let mut files = BTreeMap::new();
        if revision == WORKTREE {
            let names = self.git(
                &[
                    "ls-files",
                    "--cached",
                    "--others",
                    "--exclude-standard",
                    "-z",
                ],
                deadline,
            )?;
            let mut size = 0;
            for name in fields(&names) {
                deadline.check()?;
                let Ok(path) = utf8(name) else { continue };
                if !selects(path) || files.contains_key(path) {
                    continue;
                }
                validate_path(path)?;
                if let Some(content) = self.read_worktree(path)? {
                    size = extend_size(size, content.len())?;
                    files.insert(path.into(), content);
                }
            }
        } else {
            files = self.blobs(&self.tree(&revision, None, deadline, selects)?, deadline)?;
        }
        deadline.progress("captured_files", files.len());
        Ok(Frozen::new(revision, files))
    }

    /// The commit `HEAD` names, or `None` while the current branch is unborn
    /// (no commit yet). Any other resolution failure is an error.
    pub fn head_commit(&self, deadline: &Deadline) -> Result<Option<String>> {
        let error = match self.pin("HEAD", deadline) {
            Ok(commit) => return Ok(Some(commit)),
            Err(error) if error.category != crate::Category::Invalid => return Err(error),
            Err(error) => error,
        };
        // An unborn branch: HEAD is a symbolic ref whose target does not exist.
        let Ok(target) = self.git(&["symbolic-ref", "-q", "HEAD"], deadline) else {
            return Err(error);
        };
        let target = utf8(&target)?.trim_end_matches('\n');
        if !target.starts_with("refs/") {
            return Err(error);
        }
        let existing = self.git(
            &["for-each-ref", "--format=%(objectname)", target],
            deadline,
        )?;
        if existing.iter().all(u8::is_ascii_whitespace) {
            Ok(None)
        } else {
            Err(error)
        }
    }

    /// Regular blobs of the frozen Git index (stage 0), read from Git objects
    /// only: unstaged edits and untracked files are never consulted. Gitlinks
    /// (submodules) carry no content here and are skipped; unmerged entries
    /// make the index unsupported.
    fn index_objects(
        &self,
        path: Option<&str>,
        deadline: &Deadline,
        selects: impl Fn(&str) -> bool,
    ) -> Result<BTreeMap<String, String>> {
        let mut args = vec!["ls-files", "--stage", "-z", "--"];
        args.extend(path);
        let bytes = self.git(&args, deadline)?;
        let mut objects = BTreeMap::new();
        for record in fields(&bytes) {
            deadline.check()?;
            let tab = record
                .iter()
                .position(|byte| *byte == b'\t')
                .ok_or_else(|| Error::invalid("invalid Git index entry"))?;
            let metadata = utf8(&record[..tab])?;
            let mut parts = metadata.split(' ');
            let (Some(mode), Some(oid), Some(stage), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return Err(Error::invalid("invalid Git index entry"));
            };
            if stage != "0" {
                return Err(Error::unsupported(
                    "the Git index has unmerged entries; resolve the conflicts first",
                ));
            }
            let Ok(path) = utf8(&record[tab + 1..]) else {
                continue;
            };
            if mode == GITLINK_MODE || !selects(path) {
                continue;
            }
            validate_path(path)?;
            if !matches!(mode, "100644" | "100755") {
                return Err(Error::invalid(format!("non-regular Git entry {path:?}")));
            }
            objects.insert(path.into(), oid.into());
        }
        Ok(objects)
    }

    /// Capture the staged content (the [`INDEX`] pseudo-revision).
    pub fn capture_index(
        &self,
        deadline: &Deadline,
        selects: impl Fn(&str) -> bool,
    ) -> Result<Frozen> {
        let files = self.blobs(&self.index_objects(None, deadline, selects)?, deadline)?;
        deadline.progress("captured_files", files.len());
        Ok(Frozen::new(INDEX.into(), files))
    }

    /// The staged `.sci-gate.toml`, if any. Informative only: the trusted
    /// policy always comes from the base commit.
    pub fn index_policy_bytes(&self, deadline: &Deadline) -> Result<Option<Vec<u8>>> {
        let path = crate::policy::POLICY_FILE;
        let objects = self.index_objects(Some(path), deadline, |name| name == path)?;
        Ok(self.blobs(&objects, deadline)?.remove(path))
    }

    /// Staged changes of the index relative to `base` (every index entry when
    /// `base` is `None`, i.e. on an unborn branch), from NUL-delimited raw
    /// records with rename detection.
    pub fn staged_changes(
        &self,
        base: Option<&str>,
        deadline: &Deadline,
    ) -> Result<Vec<StagedChange>> {
        let Some(base) = base else {
            let bytes = self.git(&["ls-files", "--stage", "-z"], deadline)?;
            let mut changes = Vec::new();
            for record in fields(&bytes) {
                let tab = record
                    .iter()
                    .position(|byte| *byte == b'\t')
                    .ok_or_else(|| Error::invalid("invalid Git index entry"))?;
                let metadata = utf8(&record[..tab])?;
                let path = String::from_utf8_lossy(&record[tab + 1..]).into_owned();
                if changes
                    .last()
                    .is_some_and(|last: &StagedChange| last.path == path)
                {
                    continue;
                }
                let unmerged = metadata.split(' ').nth(2).is_some_and(|stage| stage != "0");
                changes.push(StagedChange {
                    status: if unmerged { 'U' } else { 'A' },
                    path,
                    old_path: None,
                    gitlink: metadata.starts_with(GITLINK_MODE),
                });
            }
            return Ok(changes);
        };
        let bytes = self.git(
            &[
                "diff",
                "--cached",
                "--raw",
                "-z",
                "--find-renames",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                base,
                "--",
            ],
            deadline,
        )?;
        let mut records = fields(&bytes);
        let mut changes = Vec::new();
        while let Some(header) = records.next() {
            deadline.check()?;
            let header = utf8(header)?;
            let parts: Vec<_> = header.trim_start_matches(':').split(' ').collect();
            let [old_mode, new_mode, _, _, status] = parts.as_slice() else {
                return Err(Error::invalid("invalid Git raw diff record"));
            };
            let status = status
                .chars()
                .next()
                .ok_or_else(|| Error::invalid("invalid Git raw diff record"))?;
            let mut path = records
                .next()
                .ok_or_else(|| Error::invalid("truncated Git raw diff"))?;
            let mut old_path = None;
            if matches!(status, 'R' | 'C') {
                old_path = Some(String::from_utf8_lossy(path).into_owned());
                path = records
                    .next()
                    .ok_or_else(|| Error::invalid("truncated Git raw diff"))?;
            }
            changes.push(StagedChange {
                status,
                path: String::from_utf8_lossy(path).into_owned(),
                old_path,
                gitlink: *old_mode == GITLINK_MODE || *new_mode == GITLINK_MODE,
            });
        }
        Ok(changes)
    }

    pub fn changes(
        &self,
        base: &Manifest,
        head: &Manifest,
        deadline: &Deadline,
    ) -> Result<Vec<sci_store::Change>> {
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--name-status",
            "-z",
            "--find-renames",
        ];
        // WORKTREE and INDEX both compare the index with `base`. Unstaged
        // reads come only from the frozen checkout, so Git never needs to
        // invoke a worktree clean filter.
        let live = matches!(head.revision.as_str(), WORKTREE | INDEX);
        if live {
            args.push("--cached");
        }
        args.push(&base.revision);
        if !live {
            args.push(&head.revision);
        }
        args.push("--");
        let bytes = self.git(&args, deadline)?;
        let mut names = fields(&bytes);
        let mut paths = BTreeMap::new();
        for path in base.hashes.keys().chain(head.hashes.keys()) {
            match (base.hashes.get(path), head.hashes.get(path)) {
                (Some(old), Some(new)) if old != new => {
                    paths.insert(path.clone(), sci_store::Change::Modified(path.clone()));
                }
                (Some(_), None) => {
                    paths.insert(path.clone(), sci_store::Change::Deleted(path.clone()));
                }
                (None, Some(_)) => {
                    paths.insert(path.clone(), sci_store::Change::Added(path.clone()));
                }
                _ => {}
            }
        }
        let mut renames = Vec::new();
        while let (Some(status), Some(path)) = (names.next(), names.next()) {
            if status.starts_with(b"R") || status.starts_with(b"C") {
                let next = names
                    .next()
                    .ok_or_else(|| Error::invalid("truncated git name-status diff"))?;
                let (Ok(old), Ok(new)) = (utf8(path), utf8(next)) else {
                    continue;
                };
                if status.starts_with(b"R")
                    && (!live || base.hashes.get(old) == head.hashes.get(new))
                    && matches!(paths.get(old), Some(sci_store::Change::Deleted(_)))
                    && matches!(paths.get(new), Some(sci_store::Change::Added(_)))
                {
                    paths.remove(old);
                    paths.remove(new);
                    renames.push(sci_store::Change::Renamed {
                        old: old.into(),
                        new: new.into(),
                    });
                }
            }
        }
        if live {
            let mut removed = BTreeMap::<_, Vec<_>>::new();
            let mut added = BTreeMap::<_, Vec<_>>::new();
            for change in paths.values() {
                match change {
                    sci_store::Change::Added(path) => added
                        .entry(&head.hashes[path])
                        .or_default()
                        .push(path.clone()),
                    sci_store::Change::Deleted(path) => removed
                        .entry(&base.hashes[path])
                        .or_default()
                        .push(path.clone()),
                    _ => {}
                }
            }
            for (hash, old) in removed {
                if let ([old], Some([new])) = (old.as_slice(), added.get(hash).map(Vec::as_slice)) {
                    paths.remove(old);
                    paths.remove(new);
                    renames.push(sci_store::Change::Renamed {
                        old: old.clone(),
                        new: new.clone(),
                    });
                }
            }
        }
        renames.extend(paths.into_values());
        Ok(renames)
    }

    fn tree(
        &self,
        revision: &str,
        path: Option<&str>,
        deadline: &Deadline,
        selects: impl Fn(&str) -> bool,
    ) -> Result<BTreeMap<String, String>> {
        let mut args = vec!["ls-tree", "-rz", revision, "--"];
        args.extend(path);
        let bytes = self.git(&args, deadline)?;
        let mut objects = BTreeMap::new();
        for record in fields(&bytes) {
            deadline.check()?;
            let tab = record
                .iter()
                .position(|byte| *byte == b'\t')
                .ok_or_else(|| Error::invalid("invalid Git tree"))?;
            let Ok(path) = utf8(&record[tab + 1..]) else {
                continue;
            };
            if !selects(path) {
                continue;
            }
            validate_path(path)?;
            let metadata = utf8(&record[..tab])?;
            if metadata.starts_with(GITLINK_MODE) {
                // Submodule commits carry no content in this repository.
                continue;
            }
            let oid = metadata
                .strip_prefix("100644 blob ")
                .or_else(|| metadata.strip_prefix("100755 blob "))
                .ok_or_else(|| Error::invalid(format!("non-regular Git entry {path:?}")))?;
            objects.insert(path.into(), oid.into());
        }
        Ok(objects)
    }

    fn blobs(
        &self,
        objects: &BTreeMap<String, String>,
        deadline: &Deadline,
    ) -> Result<BTreeMap<String, Vec<u8>>> {
        if objects.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut input = tempfile::tempfile()?;
        for oid in objects.values() {
            writeln!(input, "{oid}")?;
        }
        input.rewind()?;
        let file = self.git_run(&["cat-file", "--batch"], Some(input), deadline)?;
        let mut reader = BufReader::new(file);
        let mut size = 0;
        let mut output = BTreeMap::new();
        for (path, oid) in objects {
            deadline.check()?;
            let mut line = String::new();
            reader.read_line(&mut line)?;
            let length = line
                .trim_end()
                .strip_prefix(oid)
                .and_then(|line| line.strip_prefix(" blob "))
                .and_then(|size| size.parse::<u64>().ok())
                .ok_or_else(|| Error::invalid("invalid Git blob response"))?;
            if length > MAX_FILE_BYTES {
                return Err(Error::invalid(format!(
                    "Git file exceeds size limit: {path}"
                )));
            }
            size = extend_size(size, length as usize)?;
            let mut bytes = vec![0; length as usize];
            reader.read_exact(&mut bytes)?;
            let mut newline = [0];
            reader.read_exact(&mut newline)?;
            if newline != *b"\n" {
                return Err(Error::invalid("invalid Git batch separator"));
            }
            output.insert(path.clone(), bytes);
        }
        Ok(output)
    }

    fn read_worktree(&self, path: &str) -> Result<Option<Vec<u8>>> {
        use rustix::fs::{openat, Mode, OFlags};
        use rustix::io::Errno;
        validate_path(path)?;
        let mut directory = self.worktree.try_clone()?;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            let mut flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
            if parts.peek().is_some() {
                flags |= OFlags::DIRECTORY;
            }
            let file = match openat(&directory, part, flags, Mode::empty()) {
                Ok(fd) => File::from(fd),
                Err(Errno::NOENT) => return Ok(None),
                Err(Errno::LOOP | Errno::NOTDIR) => {
                    return Err(Error::invalid(format!("unsafe path {path:?}")))
                }
                Err(error) => return Err(std::io::Error::from(error).into()),
            };
            if parts.peek().is_some() {
                directory = file;
                continue;
            }
            if !file.metadata()?.is_file() {
                return Err(Error::invalid(format!("non-regular file {path:?}")));
            }
            let mut content = Vec::new();
            file.take(MAX_FILE_BYTES + 1).read_to_end(&mut content)?;
            if content.len() as u64 > MAX_FILE_BYTES {
                return Err(Error::invalid(format!("file exceeds size limit: {path}")));
            }
            return Ok(Some(content));
        }
        Ok(None)
    }

    fn git(&self, args: &[&str], deadline: &Deadline) -> Result<Vec<u8>> {
        let mut file = self.git_run(args, None, deadline)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn git_run(&self, args: &[&str], input: Option<File>, deadline: &Deadline) -> Result<File> {
        deadline.check()?;
        let mut output = tempfile::tempfile()?;
        let mut errors = tempfile::tempfile()?;
        let mut command = Command::new("git");
        command
            .current_dir(&self.root)
            .args([
                "--no-replace-objects",
                "--no-pager",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .stdin(input.map_or_else(Stdio::null, Stdio::from))
            .stdout(output.try_clone()?)
            .stderr(errors.try_clone()?);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = {
            let mut active = deadline.git_child.lock().unwrap();
            deadline.check()?;
            let child = command.spawn()?;
            *active = rustix::process::Pid::from_raw(child.id() as i32);
            child
        };
        loop {
            let status = {
                let mut active = deadline.git_child.lock().unwrap();
                let status = child.try_wait();
                if !matches!(status, Ok(None)) {
                    *active = None;
                }
                status?
            };
            if let Some(status) = status {
                if !status.success() {
                    errors.rewind()?;
                    let mut message = Vec::new();
                    errors.take(4096).read_to_end(&mut message)?;
                    return Err(Error::invalid(format!(
                        "Git {}: {}",
                        args[0],
                        String::from_utf8_lossy(&message).trim()
                    )));
                }
                output.rewind()?;
                return Ok(output);
            }
            if let Err(timeout) = deadline.check() {
                let mut active = deadline.git_child.lock().unwrap();
                if let Some(pid) = active.take() {
                    let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
                }
                let _ = child.wait();
                return Err(timeout);
            }
            std::thread::sleep(Duration::from_micros(500));
        }
    }
}

fn extend_size(size: usize, length: usize) -> Result<usize> {
    let size = size + length;
    if size > MAX_SNAPSHOT_BYTES {
        return Err(Error::invalid("snapshot exceeds the supported size"));
    }
    Ok(size)
}

fn fields(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
}

fn utf8(bytes: &[u8]) -> Result<&str> {
    std::str::from_utf8(bytes).map_err(|_| Error::invalid("Git returned an invalid UTF-8 record"))
}

/// One staged path: Git status letter (`A`, `M`, `D`, `R`, `C`, `T`, `U`),
/// repository-relative path and, for renames and copies, the source path.
#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct StagedChange {
    pub status: char,
    pub path: String,
    pub old_path: Option<String>,
    pub gitlink: bool,
}

#[derive(Clone)]
pub(crate) struct Manifest {
    pub revision: String,
    pub hashes: BTreeMap<String, String>,
}

pub(crate) struct Frozen {
    pub manifest: Manifest,
    pub files: BTreeMap<String, Vec<u8>>,
    pub key: String,
}

impl std::ops::Deref for Frozen {
    type Target = Manifest;
    fn deref(&self) -> &Manifest {
        &self.manifest
    }
}

impl Frozen {
    pub fn new(revision: String, files: BTreeMap<String, Vec<u8>>) -> Self {
        let hashes: BTreeMap<_, _> = files
            .iter()
            .map(|(path, bytes)| (path.clone(), sci_store::content_digest(bytes)))
            .collect();
        let key = digest(&("sci/frozen/1", &revision, &hashes));
        Self {
            manifest: Manifest { revision, hashes },
            files,
            key,
        }
    }
}

pub(crate) fn cache_dir(git_dir: &Path) -> Result<PathBuf> {
    let path = git_dir.join("sci-v1");
    if let Err(error) = fs::create_dir(&path) {
        if error.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(error.into());
        }
    }
    if !fs::symlink_metadata(&path)?.is_dir() {
        return Err(Error::invalid("unsafe SCI cache directory"));
    }
    Ok(path)
}

pub(crate) fn regular_cache_path(directory: &Path, name: &str) -> Result<PathBuf> {
    let path = directory.join(name);
    match fs::symlink_metadata(&path) {
        Ok(meta) if !meta.is_file() => Err(Error::invalid("unsafe SCI cache path")),
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(path),
    }
}
