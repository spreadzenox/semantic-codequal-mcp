mod antigravity;
mod hook;
mod init;
mod show;

use sci_app::{App, Tool};
use sci_mcp::Failure;
use serde_json::{json, Value};
use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

type AnyError = Box<dyn std::error::Error + Send + Sync>;

/// Clients give up after a minute: a first answer comes well before.
const PATIENCE: Duration = Duration::from_secs(20);

const USAGE: &str = "\
sci: what this project already has, for the agents that write its code

  sci find <words>...               functions that do what these words say
  sci find --code <file|->  --path <path>
                                    functions that do what this draft does
  sci check [--base <commit>]       what the uncommitted changes repeat
  sci callers <name> [--path <file>]
                                    who calls a function, a method or a class
  sci duplicates [<folder>] [--all] [--limit <n>]
                                    what the project already holds several times
  sci fix [<folder>] [--apply [--check <command>]] [--all]
                                    remove duplicates: the diffs, or the files changed;
                                    what makes your command fail (tests, compiler) is taken back
  sci slow [<folder>] [--all]       work that grows faster than the data, with its fix
  sci init [claude|codex|cursor|opencode|antigravity]... [--dry-run]
                                    connect the agents of this project
  sci index                         read the project now (every command does)
  sci hook                          called by the agent's client at each request and write
  sci mcp                           serve the tools to an agent over stdio
  sci <tool> --input <file|->       one tool, JSON in and out

  --repo <dir>   another project than the current directory
  --json         JSON instead of text
  --version";

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("sci: {error}");
            ExitCode::from(2)
        }
    }
}

/// The value after `name`, taken out of the arguments.
fn option(args: &mut Vec<String>, name: &str) -> Result<Option<String>, AnyError> {
    let Some(at) = args.iter().position(|a| a == name) else {
        return Ok(None);
    };
    if at + 1 >= args.len() {
        return Err(format!("{name} needs a value").into());
    }
    let value = args.remove(at + 1);
    args.remove(at);
    Ok(Some(value))
}

fn switch(args: &mut Vec<String>, name: &str) -> bool {
    let before = args.len();
    args.retain(|a| a != name);
    args.len() < before
}

fn read(from: &str) -> Result<String, AnyError> {
    let mut text = String::new();
    match from {
        "-" => std::io::stdin().read_to_string(&mut text)?,
        path => std::fs::File::open(path)
            .map_err(|e| format!("{path}: {e}"))?
            .read_to_string(&mut text)?,
    };
    Ok(text)
}

fn run(mut args: Vec<String>) -> Result<u8, AnyError> {
    if args.is_empty() || switch(&mut args, "--help") || switch(&mut args, "-h") {
        println!("{USAGE}");
        return Ok(0);
    }
    if switch(&mut args, "--version") || switch(&mut args, "-V") {
        println!("sci {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }
    // `--repo-root` is written in the configurations made by v3.
    let root = option(&mut args, "--repo")?.or(option(&mut args, "--repo-root")?);
    if args.first().is_some_and(|a| a == "hook") {
        let client = match args.get(1).map(String::as_str) {
            Some("cursor") => hook::Client::Cursor,
            Some("antigravity") => hook::Client::Antigravity,
            _ => hook::Client::Claude,
        };
        hook::main(root.map(PathBuf::from), client);
        return Ok(0);
    }
    let root = match root {
        Some(root) => PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    let json = switch(&mut args, "--json");
    let app = App::open(&root, None).map_err(|e| format!("{}: {e}", root.display()))?;
    let command = args.remove(0);
    let (tool, input) = match command.as_str() {
        "mcp" => {
            // `sci mcp serve` was the only form before v4.
            args.retain(|a| a != "serve");
            nothing_left(&args)?;
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?;
            runtime.block_on(sci_mcp::serve_stdio(app.patient(PATIENCE)))?;
            return Ok(0);
        }
        "init" => {
            let dry = switch(&mut args, "--dry-run");
            // `--client name` is the form of v3.
            args.retain(|a| a != "--client");
            let clients = args
                .iter()
                .map(|a| init::Client::parse(a).ok_or_else(|| format!("unknown agent {a:?}")))
                .collect::<Result<Vec<_>, _>>()?;
            for line in init::run(app.engine().root(), &clients, dry)? {
                println!("{line}");
            }
            if !dry {
                let ready = app.ready(|_, _| {})?;
                app.libraries(&ready, Duration::MAX);
                show::index(&app, &ready, false);
            }
            return Ok(0);
        }
        "index" => {
            nothing_left(&args)?;
            let live = std::io::stderr().is_terminal();
            let ready = app.ready(|done, all| {
                if live {
                    eprint!("\rreading {done} / {all}");
                }
            })?;
            app.libraries(&ready, Duration::MAX);
            if live {
                eprint!("\r\x1b[K");
            }
            show::index(&app, &ready, json);
            return Ok(0);
        }
        "find" => {
            let code = option(&mut args, "--code")?;
            let path = option(&mut args, "--path")?;
            let limit = option(&mut args, "--limit")?.map_or(Ok(5), |n| n.parse::<usize>())?;
            let input = match code {
                Some(from) => {
                    nothing_left(&args)?;
                    let known = |p: &str| !p.rsplit('/').next().unwrap_or(p).contains('.') || sci_langs::lang_of(p, "").is_some();
                    if from != "-" && !known(&from) {
                        return Err(format!("{from} is not code in a language sci reads").into());
                    }
                    let path = path.or_else(|| (from != "-").then(|| from.clone()));
                    json!({"code": read(&from)?, "path": path, "limit": limit})
                }
                None if args.is_empty() => return Err("find what? See sci --help".into()),
                None => json!({"words": args.join(" "), "limit": limit}),
            };
            (Tool::Find, input)
        }
        "check" => {
            let base = option(&mut args, "--base")?.unwrap_or_else(|| "HEAD".into());
            nothing_left(&args)?;
            (Tool::Check, json!({"base": base}))
        }
        "callers" => {
            let mut input = json!({});
            if let Some(path) = option(&mut args, "--path")? {
                input["path"] = path.into();
            }
            if args.is_empty() {
                return Err("callers needs a name".into());
            }
            input["name"] = args.remove(0).into();
            nothing_left(&args)?;
            (Tool::Callers, input)
        }
        "duplicates" => {
            let mut input = json!({"all": switch(&mut args, "--all")});
            if let Some(limit) = option(&mut args, "--limit")? {
                input["limit"] = limit.parse::<usize>()?.into();
            }
            if !args.is_empty() {
                input["under"] = args.remove(0).into();
            }
            nothing_left(&args)?;
            (Tool::Duplicates, input)
        }
        "fix" => {
            let (apply, all) = (switch(&mut args, "--apply"), switch(&mut args, "--all"));
            let check = option(&mut args, "--check")?;
            let under = if args.is_empty() { String::new() } else { args.remove(0) };
            nothing_left(&args)?;
            let answer = sci_app::fix(&app, &under, all, apply, check.as_deref())?;
            if json {
                println!("{answer}");
            } else {
                print!("{}", show::fix(&answer));
            }
            // Asked to write, and did not.
            return Ok(u8::from(answer["held"].as_array().is_some_and(|h| !h.is_empty())));
        }
        "slow" => {
            let all = switch(&mut args, "--all");
            let under = if args.is_empty() { String::new() } else { args.remove(0) };
            nothing_left(&args)?;
            let answer = sci_app::slow(&app, under.trim_start_matches("./"), all)?;
            if json {
                println!("{answer}");
            } else {
                print!("{}", show::slow(&answer));
            }
            return Ok(0);
        }
        name => {
            let tool = Tool::parse(name).ok_or("unknown command; see sci --help")?;
            let from = option(&mut args, "--input")?.unwrap_or_else(|| "-".into());
            nothing_left(&args)?;
            let answer = answer(&app, tool, serde_json::from_str(&read(&from)?)?)?;
            return print(tool, &answer, true);
        }
    };
    let answer = answer(&app, tool, input)?;
    print(tool, &answer, json)
}

fn nothing_left(args: &[String]) -> Result<(), AnyError> {
    match args.first() {
        Some(arg) => Err(format!("unexpected {arg:?}; see sci --help").into()),
        None => Ok(()),
    }
}

fn answer(app: &App, tool: Tool, input: Value) -> Result<Value, AnyError> {
    app.run(tool, input).map_err(|e| match e {
        Failure::Invocation(why) | Failure::Tool(why) => why.into(),
    })
}

/// 1 when a check found something, so that a script can stop on it.
fn print(tool: Tool, answer: &Value, json: bool) -> Result<u8, AnyError> {
    let mut out = std::io::stdout().lock();
    if json {
        serde_json::to_writer(&mut out, answer)?;
        writeln!(out)?;
    } else {
        write!(out, "{}", show::text(tool, answer))?;
    }
    out.flush()?;
    let alerts = answer["alerts"].as_array().is_some_and(|a| !a.is_empty());
    Ok(u8::from(tool == Tool::Check && alerts))
}
