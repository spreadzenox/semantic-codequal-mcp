mod doctor;
mod index;
mod init;
mod models;

use sci_core::{Engine, Tool};
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

pub(crate) type AnyError = Box<dyn std::error::Error + Send + Sync>;

const USAGE: &str = "sci [--repo-root <path>] <tool-in-kebab-case> --input <file|-> --json\nsci [--repo-root <path>] mcp serve [--http <address:port>]\nsci [--repo-root <path>] init --client claude|codex|cursor|opencode [--depth 0|1|2] [--hook] [--no-index] [--dry-run]\nsci [--repo-root <path>] index [--depth 0|1|2]\nsci [--repo-root <path>] doctor --json\nsci [--repo-root <path>] check-staged [--timeout-ms <n>]\nsci models status [--json] | path | install [<directory|archive.tar.gz|https url>] [--depth 1|2] [--to <directory>] [--sha256 <hex>]\nsci --version | -V | --help | -h";

fn main() -> ExitCode {
    ExitCode::from(exit_code(run(std::env::args_os().skip(1).collect())))
}

/// Map a command outcome to the process exit code: `0` success, `1`
/// blocking/not-ready, `2` technical or usage error.
fn exit_code(result: Result<u8, AnyError>) -> u8 {
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("sci: {error}");
            2
        }
    }
}

fn run(mut args: Vec<OsString>) -> Result<u8, AnyError> {
    if args.is_empty() || args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        for tool in Tool::ALL {
            println!("  {}", tool.name().replace('_', "-"));
        }
        return Ok(0);
    }
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        println!("sci {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }
    let mut root = std::env::var_os("SCI_REPO_ROOT").map(PathBuf::from);
    let mut explicit_root = false;
    if let Some(position) = args.iter().position(|arg| arg == "--repo-root") {
        if args.len() <= position + 1 {
            return Err("--repo-root requires a path".into());
        }
        root = Some(PathBuf::from(args.remove(position + 1)));
        args.remove(position);
        explicit_root = true;
    }
    let command = args.first().and_then(|arg| arg.to_str());
    if command == Some("models") {
        // Model management needs no repository.
        return models::run(&args[1..]);
    }
    let root = root.unwrap_or(std::env::current_dir()?);
    if command == Some("init") {
        // `sci init` only needs the resolved repository directory and must not
        // create cache state before planning its changes: it builds the
        // index last, once its files are written.
        let resolved = resolve_repo_root(&root)?;
        let forwarded = explicit_root.then_some(resolved.as_path());
        return init::run(&resolved, forwarded, &args[1..]);
    }
    let engine = Engine::new(root)?;
    match command {
        Some("mcp") => return serve(engine, &args),
        Some("index") => return index::run(&engine, &args[1..]),
        Some("doctor") => return doctor::run(&engine, &args[1..]),
        Some("check-staged") => return doctor::check_staged(&engine, &args[1..]),
        _ => {}
    }
    let tool = args
        .first()
        .and_then(|arg| arg.to_str())
        .and_then(|name| Tool::parse(&name.replace('-', "_")))
        .ok_or("unknown command; use sci --help")?;
    let mut input = None;
    let mut json = false;
    let mut options = args.iter().skip(1);
    while let Some(option) = options.next() {
        match option.to_str() {
            Some("--input") if input.is_none() => {
                input = Some(options.next().ok_or("--input requires a path or -")?)
            }
            Some("--json") if !json => json = true,
            _ => return Err(format!("invalid option {option:?}").into()),
        }
    }
    let input = input.ok_or("--input is required")?;
    if !json {
        return Err("--json is required".into());
    }
    let mut source: Box<dyn Read> = if input == "-" {
        Box::new(io::stdin().lock())
    } else {
        Box::new(std::fs::File::open(input)?)
    };
    let mut bytes = Vec::new();
    const MAX_INPUT: u64 = 2 * 1024 * 1024;
    source
        .by_ref()
        .take(MAX_INPUT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_INPUT {
        return Err("input exceeds 2 MiB".into());
    }
    let response = engine.execute(tool, serde_json::from_slice(&bytes)?)?;
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &response.json)?;
    writeln!(stdout)?;
    stdout.flush()?;
    Ok(u8::from(response.blocking))
}

/// Resolve an authorized repository root without creating any state and
/// reject paths that do not name a directory.
fn resolve_repo_root(root: &Path) -> Result<PathBuf, AnyError> {
    let resolved = root
        .canonicalize()
        .map_err(|error| format!("cannot resolve repository root {}: {error}", root.display()))?;
    if !resolved.is_dir() {
        return Err(format!("repository root {} is not a directory", resolved.display()).into());
    }
    Ok(resolved)
}

fn serve(engine: Engine, args: &[OsString]) -> Result<u8, AnyError> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    match args {
        [_, command] if command == "serve" => {
            engine.warm_up();
            runtime.block_on(sci_mcp::serve_stdio(engine))?
        }
        #[cfg(feature = "http")]
        [_, command, http, address] if command == "serve" && http == "--http" => {
            let token = std::env::var("SCI_MCP_TOKEN").map_err(|_| {
                "SCI_MCP_TOKEN is required for --http (min 24 printable ASCII chars)"
            })?;
            let address = address.to_str().ok_or("invalid HTTP address")?.parse()?;
            engine.warm_up();
            runtime.block_on(sci_mcp::serve_http(engine, address, token))?;
        }
        #[cfg(not(feature = "http"))]
        [_, command, http, _] if command == "serve" && http == "--http" => {
            return Err(
                "this sci build has no HTTP transport (rebuild with --features http)".into(),
            )
        }
        _ => return Err(USAGE.into()),
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_code_maps_success_blocking_and_error() {
        assert_eq!(exit_code(Ok(0)), 0);
        assert_eq!(exit_code(Ok(1)), 1);
        assert_eq!(exit_code(Err(std::io::Error::other("boom").into())), 2);
    }

    #[test]
    fn usage_documents_v3_commands() {
        for expected in [
            "init --client claude|codex|cursor|opencode [--depth 0|1|2] [--hook] [--no-index] [--dry-run]",
            "index [--depth 0|1|2]",
            "doctor --json",
            "check-staged [--timeout-ms <n>]",
        ] {
            assert!(USAGE.contains(expected), "missing {expected:?} in usage");
        }
    }
}
