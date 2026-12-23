//! `sci models`: where the learned models live and how they get there.
//!
//! ```text
//! sci models status [--json]
//! sci models path
//! sci models install [<directory>|<archive.tar.gz>|<https url>] [--depth 1|2]
//!                    [--to <directory>] [--sha256 <hex>]
//! ```
//!
//! A model set is a directory with `structural/` (depth 1), and for depth 2
//! `full/` and `encoder/`. `install` copies one from a directory, unpacks one
//! from a gzip tarball, or downloads the tarball first (with `curl`). Without
//! a source it downloads the release archive of this version. The target is
//! `--to`, else `SCI_MODEL_DIR`, else the default directory, which `sci` reads
//! when `SCI_MODEL_DIR` is not set.

use crate::AnyError;
use sci_core::ml;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Subdirectories of a model set.
const PARTS: [&str; 3] = ["structural", "full", "encoder"];
/// Release archives of this version: depth 1, and what depth 2 adds.
const RELEASE: &str = concat!(
    "https://github.com/spreadzenox/semantic-codequal-mcp/releases/download/v",
    env!("CARGO_PKG_VERSION"),
);
const ARCHIVES: [&str; 2] = ["sci-models-depth1.tar.gz", "sci-models-depth2.tar.gz"];
/// SHA-256 of those archives: a downloaded release archive must match, so the
/// binary only installs the models it was released with.
const ARCHIVE_SHA256: [&str; 2] = [
    "f05431d4fa6944e436c27f24797e5e66c9847511058055588ab1677aeace15d9",
    "be6df363c92f9736f1c2fc079943525d81293ed85820f9855a92fd7893fae291",
];
/// Largest file of a model set (the encoder weights).
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

pub fn run(args: &[OsString]) -> Result<u8, AnyError> {
    let words: Vec<&str> = args.iter().filter_map(|arg| arg.to_str()).collect();
    if words.len() != args.len() {
        return Err("sci models: arguments must be UTF-8".into());
    }
    match words.as_slice() {
        ["status"] => status(false),
        ["status", "--json"] => status(true),
        ["path"] => {
            println!("{}", target(None)?.display());
            Ok(0)
        }
        ["install", rest @ ..] => install(rest),
        _ => Err("usage: sci models status [--json] | path | install [<source>] [--depth 1|2] [--to <directory>] [--sha256 <hex>]".into()),
    }
}

fn target(explicit: Option<&str>) -> Result<PathBuf, AnyError> {
    explicit
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("SCI_MODEL_DIR")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .or_else(ml::default_model_dir)
        .ok_or_else(|| "no model directory: set SCI_MODEL_DIR or HOME, or pass --to".into())
}

fn status(json: bool) -> Result<u8, AnyError> {
    let dir = ml::model_dir_from_env();
    let report = ml::models_status(dir.as_deref());
    if json {
        println!("{report}");
    } else {
        print_status(&report);
    }
    let ready = report["levels"]
        .as_array()
        .is_some_and(|levels| levels.iter().any(|level| level["available"] == true));
    Ok(u8::from(!ready))
}

fn print_status(report: &serde_json::Value) {
    if report["compiled"] != true {
        println!("This sci binary was built without the learned models (depth 0 only).");
        return;
    }
    match report["model_dir"].as_str() {
        Some(dir) => println!("Model directory: {dir}"),
        None => println!(
            "No model directory. Run `sci models install`, or set SCI_MODEL_DIR. Default: {}",
            report["default_model_dir"].as_str().unwrap_or("unknown")
        ),
    }
    println!("depth 0  ready      deterministic analysis, always available");
    for level in report["levels"].as_array().into_iter().flatten() {
        let depth = level["depth"].as_u64().unwrap_or(0);
        if level["available"] == true {
            println!(
                "depth {depth}  ready      {} ({}{})",
                level["model_name"].as_str().unwrap_or("?"),
                level["route"].as_str().unwrap_or("?"),
                if level["certified"] == true {
                    ", audited"
                } else {
                    ", NOT audited: decisions withheld"
                },
            );
        } else {
            println!(
                "depth {depth}  missing    {}",
                level["note"].as_str().unwrap_or("not installed")
            );
        }
    }
}

struct Options<'a> {
    source: Option<&'a str>,
    depth: u8,
    to: Option<&'a str>,
    sha256: Option<&'a str>,
}

fn parse<'a>(args: &[&'a str]) -> Result<Options<'a>, AnyError> {
    let mut options = Options {
        source: None,
        depth: 1,
        to: None,
        sha256: None,
    };
    let mut rest = args.iter().copied();
    while let Some(arg) = rest.next() {
        let mut value = |name: &str| rest.next().ok_or(format!("{name} requires a value"));
        match arg {
            "--depth" => {
                options.depth = match value("--depth")? {
                    "1" => 1,
                    "2" => 2,
                    _ => return Err("--depth must be 1 or 2".into()),
                }
            }
            "--to" if options.to.is_none() => options.to = Some(value("--to")?),
            "--sha256" if options.sha256.is_none() => options.sha256 = Some(value("--sha256")?),
            flag if flag.starts_with("--") => return Err(format!("invalid option {flag}").into()),
            source if options.source.is_none() => options.source = Some(source),
            extra => return Err(format!("unexpected argument {extra}").into()),
        }
    }
    Ok(options)
}

fn install(args: &[&str]) -> Result<u8, AnyError> {
    let options = parse(args)?;
    let target = target(options.to)?;
    let sources: Vec<(String, Option<&str>)> = match options.source {
        Some(source) => vec![(source.to_owned(), options.sha256)],
        None if options.sha256.is_some() => {
            return Err("--sha256 checks one archive: name the source".into())
        }
        None => ARCHIVES[..usize::from(options.depth)]
            .iter()
            .zip(ARCHIVE_SHA256)
            .map(|(archive, sha256)| (format!("{RELEASE}/{archive}"), Some(sha256)))
            .collect(),
    };
    fs::create_dir_all(&target)?;
    let staging = tempdir_in(&target)?;
    let result = (|| -> Result<Vec<&'static str>, AnyError> {
        let mut installed = Vec::new();
        for (number, (source, sha256)) in sources.iter().enumerate() {
            let unpacked = staging.join(format!("set-{number}"));
            fetch(source, *sha256, &staging, &unpacked)?;
            let root = model_root(&unpacked)?;
            for part in PARTS {
                let from = root.join(part);
                if !from.is_dir() {
                    continue;
                }
                let to = target.join(part);
                let old = staging.join(format!("old-{part}-{number}"));
                if to.exists() {
                    fs::rename(&to, &old)?;
                }
                fs::rename(&from, &to)?;
                installed.push(part);
            }
            // The licence notice of the models travels with them.
            let notice = root.join("NOTICE");
            if notice.is_file() {
                fs::copy(&notice, target.join("NOTICE"))?;
            }
        }
        Ok(installed)
    })();
    let _ = fs::remove_dir_all(&staging);
    let installed = result?;
    if installed.is_empty() {
        return Err("the source holds no model set (structural/, full/ or encoder/)".into());
    }
    println!("Installed {} in {}", installed.join(", "), target.display());
    let report = ml::models_status(Some(&target));
    print_status(&report);
    if ml::default_model_dir().as_deref() != Some(target.as_path())
        && std::env::var_os("SCI_MODEL_DIR").is_none()
    {
        println!("Set SCI_MODEL_DIR={} to use it.", target.display());
    }
    Ok(0)
}

/// A fresh private directory next to the files it will be renamed into.
fn tempdir_in(parent: &Path) -> Result<PathBuf, AnyError> {
    for attempt in 0..64u32 {
        let path = parent.join(format!(".install-{}-{attempt}", std::process::id()));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err("cannot create a staging directory".into())
}

/// Put the model set named by `source` in the new directory `unpacked`.
fn fetch(
    source: &str,
    sha256: Option<&str>,
    staging: &Path,
    unpacked: &Path,
) -> Result<(), AnyError> {
    fs::create_dir(unpacked)?;
    if source.starts_with("https://") {
        let archive = staging.join("download.tar.gz");
        let status = Command::new("curl")
            .args(["--fail", "--location", "--proto", "=https", "--retry", "3"])
            .args(["--silent", "--show-error", "--output"])
            .arg(&archive)
            .arg(source)
            .status()
            .map_err(|error| format!("cannot run curl to download the models: {error}"))?;
        if !status.success() {
            return Err(format!("download failed: {source}").into());
        }
        let result = unpack(&archive, sha256, unpacked);
        let _ = fs::remove_file(&archive);
        return result;
    }
    if source.contains("://") {
        return Err("only https:// downloads are accepted".into());
    }
    let path = Path::new(source);
    if path.is_dir() {
        if sha256.is_some() {
            return Err("--sha256 checks an archive, not a directory".into());
        }
        return copy_tree(path, unpacked, 0);
    }
    unpack(path, sha256, unpacked)
}

fn unpack(archive: &Path, sha256: Option<&str>, into: &Path) -> Result<(), AnyError> {
    if let Some(expected) = sha256 {
        let actual = sha256_file(archive)?;
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(format!("archive sha256 is {actual}, expected {expected}").into());
        }
    }
    let file = fs::File::open(archive)
        .map_err(|error| format!("cannot open {}: {error}", archive.display()))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    tar.set_preserve_permissions(false);
    tar.set_overwrite(false);
    for entry in tar.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir()) {
            return Err("the archive may only hold regular files and directories".into());
        }
        if entry.size() > MAX_FILE_BYTES {
            return Err("the archive holds a file larger than 2 GiB".into());
        }
        // `unpack_in` refuses any path that leaves `into`.
        if !entry.unpack_in(into)? {
            return Err("the archive holds a path outside the model directory".into());
        }
    }
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String, AnyError> {
    use sha2::{Digest, Sha256};
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn copy_tree(from: &Path, to: &Path, depth: usize) -> Result<(), AnyError> {
    if depth > 4 {
        return Err("the model directory is nested too deeply".into());
    }
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        let target = to.join(entry.file_name());
        if meta.is_dir() {
            fs::create_dir(&target)?;
            copy_tree(&entry.path(), &target, depth + 1)?;
        } else if meta.is_file() && meta.len() <= MAX_FILE_BYTES {
            fs::copy(entry.path(), &target)?;
        } else {
            return Err(format!("{} is not a regular model file", entry.path().display()).into());
        }
    }
    Ok(())
}

/// The directory that holds `structural/`, `full/` or `encoder/`: the unpacked
/// directory itself or its only subdirectory.
fn model_root(unpacked: &Path) -> Result<PathBuf, AnyError> {
    let holds = |dir: &Path| PARTS.iter().any(|part| dir.join(part).is_dir());
    if holds(unpacked) {
        return Ok(unpacked.to_owned());
    }
    let mut inner = fs::read_dir(unpacked)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir());
    match (inner.next(), inner.next()) {
        (Some(only), None) if holds(&only) => Ok(only),
        _ => Err("the source holds no model set (structural/, full/ or encoder/)".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn tarball(path: &Path, files: &[(&str, &[u8])]) {
        let encoder = flate2::write::GzEncoder::new(
            fs::File::create(path).unwrap(),
            flate2::Compression::fast(),
        );
        let mut builder = tar::Builder::new(encoder);
        for (name, bytes) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, name, *bytes).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap();
    }

    #[test]
    fn options_are_parsed_strictly() {
        let options =
            parse(&["set.tar.gz", "--depth", "2", "--to", "/x", "--sha256", "ab"]).unwrap();
        assert_eq!(options.source, Some("set.tar.gz"));
        assert_eq!(
            (options.depth, options.to, options.sha256),
            (2, Some("/x"), Some("ab"))
        );
        assert_eq!(parse(&[]).unwrap().depth, 1);
        for bad in [
            &["--depth", "3"][..],
            &["--depth"],
            &["a", "b"],
            &["--unknown"],
            &["--to", "a", "--to", "b"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_directory_and_an_archive_install_the_same_set() {
        let dir = std::env::temp_dir().join(format!("sci-models-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let source = dir.join("source");
        write(&source.join("structural/manifest.json"), b"{}");
        write(&source.join("encoder/encoder.json"), b"{}");
        let staging = dir.join("staging");
        fs::create_dir_all(&staging).unwrap();

        let copied = staging.join("copied");
        fetch(source.to_str().unwrap(), None, &staging, &copied).unwrap();
        assert_eq!(model_root(&copied).unwrap(), copied);
        assert!(copied.join("structural/manifest.json").is_file());

        let archive = dir.join("set.tar.gz");
        tarball(
            &archive,
            &[
                ("sci-models/structural/manifest.json", b"{}"),
                ("sci-models/full/manifest.json", b"{}"),
            ],
        );
        let unpacked = staging.join("unpacked");
        let digest = sha256_file(&archive).unwrap();
        fetch(
            archive.to_str().unwrap(),
            Some(&digest),
            &staging,
            &unpacked,
        )
        .unwrap();
        assert_eq!(model_root(&unpacked).unwrap(), unpacked.join("sci-models"));

        // A wrong digest, a foreign scheme and a set-less source are refused.
        let wrong = staging.join("wrong");
        assert!(fetch(
            archive.to_str().unwrap(),
            Some(&"0".repeat(64)),
            &staging,
            &wrong
        )
        .is_err());
        assert!(fetch(
            "http://example.test/x.tar.gz",
            None,
            &staging,
            &staging.join("http")
        )
        .is_err());
        let empty = dir.join("empty.tar.gz");
        tarball(&empty, &[("readme.txt", b"no models")]);
        let none = staging.join("none");
        fetch(empty.to_str().unwrap(), None, &staging, &none).unwrap();
        assert!(model_root(&none).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
