mod antigravity;
mod apart;
mod hook;
mod instead;
mod loading;
mod show;
mod turn;

use sci_app::clean::{clean, Asked, Step};
use sci_app::{init, slow_list, wide, App, Tool};
use sci_mcp::Failure;
use serde_json::{json, Value};
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::RecvTimeoutError;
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
  sci check --list [--base <commit>]
                                    what touches these changes and may be written twice, 18
                                    lines at most, for an agent that will open and judge them
  sci guard [--base <commit>] [--strict]
                                    before a commit: what it repeats, three things at most; a
                                    warning, right about half of the time; ends with 1 when there
                                    is something. --strict: only when the new function can become
                                    a call of the old one
  sci callers <name> [--path <file>]
                                    who calls a function, a method or a class
  sci audit [<folder>] [--all] [--wide] [--limit <n>]
                                    what is repeated or unused and worth cleaning, ten things or fewer
  sci duplicates [<folder>] [--all] [--limit <n>]
                                    what the project already holds several times
  sci duplicates [<folder>] --list [--limit <n>] [--skip <n>]
                                    the 300 surest that may be, one line each, by file, for an
                                    agent that will open and judge them
  sci fix [<folder>] [--apply [--check <command>]] [--all] [--name <id>=<name>]...
                                    remove duplicates: the diffs, or the files changed;
                                    what makes your command fail (tests, compiler) is taken back;
                                    with --name or --apply, a compiler of this machine that runs no
                                    code of the project reads each in a copy, before and after, and
                                    what it refuses is not given; --check auto: the others too
                                    (cargo: build scripts and macros; dotnet: build tasks; the tsc
                                    of node_modules); --check no: none
                                    C++, C#, Go, Rust, Kotlin, Swift: --apply writes only with
                                    --check <command>, too many compile and are wrong
                                    --all: also where sci had to choose the file; a name that sci
                                    made up is never written, it waits for --name
                                    --name: only those, with the name they asked for;
                                    '<id>=<name>(value as better: Type) -> Type in <file> // What it does.'
                                    where they ask for more
  sci clean [<folder>] [--lines] [--skip <n>]
                                    the work of an agent that writes once what is written several
                                    times, step by step, with the 20 surest; --lines: to make the
                                    project shorter, the most lines first. Nothing is changed here
  sci clean --step reread|doubts|mend [--lines] [--doubts <file|->]
                                    the next steps, each for an agent that starts afresh
  sci unused [<folder>] [--all]     code that nothing names; --all adds what is less sure
  sci unused [<folder>] --patch|--apply [--all] [--check <command>] [--tests] [--only <id>]...
                                    takes it out, with what only it used: the diff, or the
                                    files changed; what makes your command fail stays;
                                    --tests: also what only tests use, and these tests;
                                    --only: these, even what others may use if the package
                                    is published, which --all leaves
  sci slow [<folder>] --list [--base <file>] [--limit <n>] [--skip <n>]
                                    every function that may be slow, one line each, for an
                                    agent that will open and judge them: what starts it, and
                                    what is seen in it; --base: how many rows its tables hold
  sci slow [--against <commit>] [--base <file>] --run <command>
                                    runs your tests (Python with SQLite), then again with ten
                                    times the rows: the statements sent as often as there are
                                    rows, the indexes missing; --against: what changed since;
                                    --base: your own SQLite file, opened to read, for its
                                    schema and how many rows each table holds, no value
  sci slow [<folder>] [--all]       without running: how many places may be slow, not proven;
                                    --all shows them; with nothing sure, it points to the list
  sci init [claude|codex|cursor|opencode|antigravity|muse]... [--dry-run]
                                    connect the agents of this project
  sci init --remove [claude|codex|cursor|opencode|antigravity|muse]... [--dry-run]
                                    take out what `sci init` put in, for these agents or all
  sci index                         read the project now (every command does)
  sci hook                          called by the agent's client at each request and write
  sci mcp                           serve the tools to an agent over stdio
  sci <tool> --input <file|->       one tool, JSON in and out

  --repo <dir>   another project than the current directory
  --anyway       read it even when it is your home folder, the temporary one or the whole disk
  --json         JSON instead of text
  --version";

/// What the command ends with, known before it writes: a reader that leaves early changes nothing of it.
static CODE: AtomicU8 = AtomicU8::new(0);

fn ends(found: bool) -> u8 {
    CODE.store(found.into(), Ordering::Relaxed);
    found.into()
}

/// `sci audit | head`: the reader has what it wanted and closed the pipe. That is an end, not a fault to report.
fn end_with_the_reader() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |fault| {
        let said = fault.payload().downcast_ref::<String>().map_or("", String::as_str);
        if said.starts_with("failed printing to std") && said.contains("os error 32") {
            std::process::exit(CODE.load(Ordering::Relaxed).into());
        }
        usual(fault);
    }));
}

fn main() -> ExitCode {
    end_with_the_reader();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let json = args.iter().take_while(|a| *a != "--").any(|a| a == "--json");
    match run(args) {
        Ok(code) => ExitCode::from(code),
        Err(error) if error.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe) => ExitCode::from(CODE.load(Ordering::Relaxed)),
        Err(error) => {
            if json {
                CODE.store(2, Ordering::Relaxed);
                println!("{}", json!({"error": error.to_string()}));
            } else {
                eprintln!("sci: {error}");
            }
            ExitCode::from(2)
        }
    }
}

/// The value after `name`, taken out of the arguments: `--limit 5` or `--limit=5`.
fn option(args: &mut Vec<String>, name: &str) -> Result<Option<String>, AnyError> {
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    if let Some(at) = args[..end].iter().position(|a| a.strip_prefix(name).is_some_and(|rest| rest.starts_with('='))) {
        return Ok(Some(args.remove(at)[name.len() + 1..].to_owned()));
    }
    let Some(at) = args[..end].iter().position(|a| a == name) else {
        return Ok(None);
    };
    if at + 1 >= end {
        return Err(format!("{name} needs a value").into());
    }
    let value = args.remove(at + 1);
    args.remove(at);
    Ok(Some(value))
}

fn switch(args: &mut Vec<String>, name: &str) -> bool {
    let before = args.len();
    let mut words = false;
    args.retain(|a| {
        words |= a == "--";
        words || a != name
    });
    args.len() < before
}

/// A number that an option may take.
fn number(args: &mut Vec<String>, name: &str, most: usize) -> Result<Option<usize>, AnyError> {
    let Some(written) = option(args, name)? else { return Ok(None) };
    match written.parse() {
        Ok(n) if (1..=most).contains(&n) => Ok(Some(n)),
        _ => Err(format!("{name} takes a number from 1 to {most}, not {written:?}").into()),
    }
}

/// What is left once the options of a command are taken: up to `most` words. An
/// option nobody knows is refused, never taken for one of them; `--` ends the options.
fn words(args: Vec<String>, command: &str, most: usize) -> Result<Vec<String>, AnyError> {
    let mut out = Vec::new();
    let mut open = true;
    for arg in args {
        if open && arg == "--" {
            open = false;
        } else if open && arg.len() > 1 && arg.starts_with('-') && !arg.contains(char::is_whitespace) {
            return Err(format!("unknown option {arg} for `sci {command}`; see sci --help").into());
        } else if out.len() == most {
            return Err(format!("unexpected {arg:?} after `sci {command}`; see sci --help").into());
        } else {
            out.push(arg);
        }
    }
    Ok(out)
}

/// The project of the folder given to a command, when it is not the one around `here`: that one is read, not the
/// folder where the command was typed, which may hold everything its owner has. What is left of `args` is said from there.
fn elsewhere(args: &mut Vec<String>, here: &Path) -> Option<PathBuf> {
    let valued = ["--check", "--name", "--only", "--limit", "--skip", "--against", "--base", "--step", "--doubts"];
    let at = (0..args.len()).find(|&i| !args[i].starts_with('-') && (i == 0 || !valued.contains(&args[i - 1].as_str())))?;
    let folder = here.join(&args[at]).canonicalize().ok().filter(|f| f.is_dir())?;
    let here = here.canonicalize().ok()?;
    let top = |of: &Path| of.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf);
    let (its, ours) = (top(&folder), top(&here));
    if its == ours && (its.is_some() || folder.starts_with(&here) && wide::refused(&here).is_none()) {
        return None;
    }
    let root = its.unwrap_or_else(|| folder.clone());
    match folder.strip_prefix(&root).ok()?.to_str()? {
        "" => drop(args.remove(at)),
        rest => args[at] = rest.to_owned(),
    }
    Some(root)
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

/// The standard input, when something comes soon: an agent's shell may leave it open with nobody at the other end.
fn piped() -> Result<Option<String>, AnyError> {
    const SOON: Duration = Duration::from_secs(2);
    if std::io::stdin().is_terminal() {
        return Ok(None);
    }
    let (say, heard) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let (mut first, mut input) = ([0; 1], std::io::stdin().lock());
        let n = input.read(&mut first)?;
        let _ = say.send(());
        let mut text = first[..n].to_vec();
        input.read_to_end(&mut text).map(|_| text)
    });
    if heard.recv_timeout(SOON) == Err(RecvTimeoutError::Timeout) {
        return Ok(None);
    }
    let text = reader.join().map_err(|_| "the standard input cannot be read")??;
    Ok(Some(String::from_utf8(text)?))
}

fn run(mut args: Vec<String>) -> Result<u8, AnyError> {
    // All that follows is a command, with its own options.
    let mut watched = args.iter().position(|a| a == "--run").filter(|_| args.iter().any(|a| a == "slow")).map(|at| args.split_off(at).split_off(1));
    // One quoted command, with a space in it and no file of that name, is the
    // whole command: what follows it is read as sci's own options again. A
    // first word without a space keeps all that follows as its own.
    let whole = watched.as_ref().is_some_and(|command| {
        let Some(first) = command.first() else { return false };
        if !first.contains(' ') || Path::new(first).exists() {
            return false;
        }
        let repo = args.iter().find_map(|a| a.strip_prefix("--repo-root=").or_else(|| a.strip_prefix("--repo="))).or_else(|| {
            args.windows(2).find_map(|pair| (pair[0].as_str() == "--repo" || pair[0].as_str() == "--repo-root").then_some(pair[1].as_str()))
        });
        repo.is_none_or(|root| !Path::new(root).join(first).exists())
    });
    if whole {
        match watched.take() {
            Some(mut command) if !command.is_empty() => {
                let line = command.remove(0);
                args.extend(command);
                watched = Some(vec![line]);
            }
            other => watched = other,
        }
    }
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
    let anyway = switch(&mut args, "--anyway");
    if args.first().is_some_and(|a| a == "hook") {
        let known = init::Client::ALL.iter().map(|c| c.name()).collect::<Vec<_>>();
        if let Some(name) = args.get(1).filter(|a| init::Client::parse(a).is_none()) {
            eprintln!("sci: unknown agent {name:?} for the hook; known: {}", known.join(", "));
            return Ok(0);
        }
        let client = match args.get(1).map(String::as_str) {
            Some("cursor") => hook::Client::Cursor,
            Some("antigravity") => hook::Client::Antigravity,
            _ => hook::Client::Claude,
        };
        hook::main(root.map(PathBuf::from), anyway, client);
        return Ok(0);
    }
    let json = switch(&mut args, "--json");
    if args.is_empty() {
        return Err("no command; see sci --help".into());
    }
    let command = args.remove(0);
    let root = match root {
        Some(root) => PathBuf::from(root),
        None => {
            let here = std::env::current_dir()?;
            let folders = matches!(command.as_str(), "duplicates" | "audit" | "clean" | "fix" | "unused" | "slow");
            folders.then(|| elsewhere(&mut args, &here)).flatten().unwrap_or(here)
        }
    };
    let none = |args: Vec<String>| words(args, &command, 0).map(drop);
    let folder = |args: Vec<String>| Ok::<_, AnyError>(words(args, &command, 1)?.pop());
    if command.starts_with('-') {
        return Err(format!("unknown option {command}; see sci --help").into());
    }
    if let Some(why) = wide::refused(&root).filter(|_| !anyway) {
        if command != "mcp" {
            return Err(why.into());
        }
        // A server that ends says nothing to the agent.
        args.retain(|a| a != "serve");
        none(args)?;
        eprintln!("sci: {why}");
        serve(wide::Waiting::new(root, served))?;
        return Ok(0);
    }
    let app = App::open_anyway(&root, None).map_err(|e| format!("{}: {e}", root.display()))?;
    if let Some(said) = wide::side_by_side(&root) {
        eprintln!("sci: {said}");
    }
    let (tool, input) = match command.as_str() {
        "mcp" => {
            // `sci mcp serve` was the only form before v4.
            args.retain(|a| a != "serve");
            none(args)?;
            serve(served(app))?;
            return Ok(0);
        }
        "init" => {
            let dry = switch(&mut args, "--dry-run");
            let remove = switch(&mut args, "--remove");
            // `--client name` is the form of v3.
            args.retain(|a| a != "--client");
            let clients = words(args, &command, usize::MAX)?
                .iter()
                .map(|a| init::Client::parse(a).ok_or_else(|| format!("unknown agent {a:?}")))
                .collect::<Result<Vec<_>, _>>()?;
            let done = if remove { init::remove(&app.folder(), &clients, dry)? } else { init::run(&app.folder(), &clients, dry)? };
            if json {
                println!("{}", done.json(dry));
            } else {
                done.lines().iter().for_each(|line| println!("{line}"));
            }
            if !dry && !remove {
                let ready = app.ready(|_, _| {})?;
                app.libraries(&ready, Duration::MAX);
                // One answer: what was read is said by `sci index --json`.
                if !json {
                    show::index(&app, &ready, false);
                }
            }
            return Ok(0);
        }
        "index" => {
            none(args)?;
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
            let limit = number(&mut args, "--limit", 20)?.unwrap_or(5);
            let input = match code {
                Some(from) => {
                    none(args)?;
                    let known = |p: &str| !p.rsplit('/').next().unwrap_or(p).contains('.') || sci_langs::lang_of(p, "").is_some();
                    if from != "-" && !known(&from) {
                        return Err(format!("{from} is not code in a language sci reads").into());
                    }
                    let path = path.or_else(|| (from != "-").then(|| from.clone()));
                    let mut input = json!({"code": read(&from)?, "path": path, "limit": limit});
                    if from != "-" {
                        input["from"] = from.into();
                    }
                    input
                }
                None => {
                    let asked = words(args, &command, usize::MAX)?.join(" ");
                    if asked.trim().is_empty() {
                        return Err("find what? See sci --help".into());
                    }
                    json!({"words": asked, "limit": limit})
                }
            };
            (Tool::Find, input)
        }
        "check" => {
            let base = option(&mut args, "--base")?.unwrap_or_else(|| "HEAD".into());
            let list = switch(&mut args, "--list");
            none(args)?;
            (Tool::Check, json!({"base": base, "list": list}))
        }
        "guard" => {
            let base = option(&mut args, "--base")?.unwrap_or_else(|| "HEAD".into());
            let (all, strict) = (switch(&mut args, "--all"), switch(&mut args, "--strict"));
            none(args)?;
            let answer = sci_app::audit::guard::guard(&app, &base, all, strict)?;
            let code = ends(holds(&answer, "stop") || holds(&answer, "broken") || holds(&answer, "names"));
            if json {
                println!("{answer}");
            } else {
                print!("{}", show::guard(&answer));
            }
            return Ok(code);
        }
        "callers" => {
            let mut input = json!({});
            if let Some(path) = option(&mut args, "--path")? {
                input["path"] = path.into();
            }
            input["name"] = words(args, &command, 1)?.pop().ok_or("callers needs a name")?.into();
            (Tool::Callers, input)
        }
        "audit" | "duplicates" => {
            // With `--input`, the command is the tool, as for every tool.
            if let Some(from) = option(&mut args, "--input")? {
                none(args)?;
                let tool = if command == "audit" { Tool::Audit } else { Tool::Duplicates };
                let answer = answer(&app, tool, serde_json::from_str(&read(&from)?)?)?;
                return print(tool, &answer, true);
            }
            let mut input = json!({"all": switch(&mut args, "--all")});
            // Not in the help: proposed for agents, and not measured yet.
            if command == "audit" && switch(&mut args, "--wide") {
                input["wide"] = true.into();
            }
            let list = command == "duplicates" && switch(&mut args, "--list");
            if list {
                input["list"] = true.into();
                if let Some(skip) = number(&mut args, "--skip", 100_000)? {
                    input["skip"] = skip.into();
                }
            }
            let most = if command == "audit" { 100 } else if list { sci_app::list::MOST } else { 200 };
            if let Some(limit) = number(&mut args, "--limit", most)? {
                input["limit"] = limit.into();
            }
            if let Some(folder) = folder(args)? {
                input["under"] = folder.into();
            }
            (if command == "audit" { Tool::Audit } else { Tool::Duplicates }, input)
        }
        "fix" => {
            let (apply, all) = (switch(&mut args, "--apply"), switch(&mut args, "--all"));
            let check = option(&mut args, "--check")?;
            let mut names = Vec::new();
            while let Some(name) = option(&mut args, "--name")? {
                let (id, name) = name.split_once('=').ok_or("--name takes <id>=<name>, with the id that `sci fix` gives")?;
                names.push((id.to_owned(), name.to_owned()));
            }
            let answer = sci_app::fix(&app, folder(args)?.as_deref(), all, apply, check.as_deref(), &names)?;
            // Asked to write, and did not.
            let some = |key: &str| answer[key].as_array().is_some_and(|h| !h.is_empty());
            let code = ends(some("held") || some("unknown") || !names.is_empty() && some("refused"));
            if json {
                println!("{answer}");
            } else {
                print!("{}", show::fix(&answer));
            }
            return Ok(code);
        }
        "unused" => {
            let all = switch(&mut args, "--all");
            let (patch, apply) = (switch(&mut args, "--patch"), switch(&mut args, "--apply"));
            let tests = switch(&mut args, "--tests");
            let check = option(&mut args, "--check")?;
            let mut only = Vec::new();
            while let Some(id) = option(&mut args, "--only")? {
                only.push(id);
            }
            if patch || apply {
                let answer = sci_app::trim(&app, folder(args)?.as_deref(), &only, tests, all, apply, check.as_deref())?;
                let code = ends(answer["unknown"].as_array().is_some_and(|u| !u.is_empty()));
                if json {
                    println!("{answer}");
                } else {
                    print!("{}", show::trimmed(&answer));
                }
                return Ok(code);
            }
            if check.is_some() || tests || !only.is_empty() {
                return Err("--check, --only and --tests go with --apply or --patch".into());
            }
            let state = app.engine().refresh(|_, _| {})?;
            let under = app.scope(&state, folder(args)?.as_deref()).map_err(std::io::Error::other)?;
            let report = sci_dead::analyze(sci_dead::At { root: app.engine().root(), cache: Some(app.engine().cache()) }, &under)?;
            let report = if all { report } else { report.short() };
            if json {
                println!("{}", serde_json::to_string(&report)?);
            } else {
                print!("{}", show::unused(&report, all));
            }
            return Ok(0);
        }
        "clean" => {
            let step = option(&mut args, "--step")?.map_or(Ok(Step::Write), |s| Step::parse(&s).ok_or_else(|| format!("--step takes write, reread, doubts or mend, not {s:?}")))?;
            let (lines, skip) = (switch(&mut args, "--lines"), number(&mut args, "--skip", 180)?.unwrap_or(0));
            let from = option(&mut args, "--doubts")?;
            let folder = folder(args)?;
            let doubts = match (step, from) {
                (Step::Mend, None) => Some(piped()?.ok_or("mend needs the last message of the doubts step, and nothing came on the standard input: --doubts <file>, or --doubts - to wait for it")?),
                (Step::Mend, Some(from)) => Some(read(&from)?),
                (_, Some(_)) => return Err("--doubts goes with --step mend".into()),
                _ => None,
            };
            let text = clean(&app, &Asked { step, under: folder.as_deref(), lines, skip, doubts: doubts.as_deref() }).map_err(why)?;
            if json {
                println!("{}", json!({"step": step.name(), "request": text}));
            } else {
                print!("{text}");
            }
            return Ok(0);
        }
        "slow" => {
            let all = switch(&mut args, "--all");
            let commit = option(&mut args, "--against")?;
            let base = option(&mut args, "--base")?;
            if watched.is_none() && switch(&mut args, "--list") {
                let skip = number(&mut args, "--skip", 100_000)?.unwrap_or(0);
                let limit = number(&mut args, "--limit", slow_list::MOST)?.unwrap_or(slow_list::MOST);
                let answer = slow_list::slow_list(&app, folder(args)?.as_deref(), base.as_deref().map(Path::new), skip, limit)?;
                if json {
                    println!("{answer}");
                } else {
                    print!("{}", show::list(&answer));
                }
                return Ok(0);
            }
            if base.is_some() && (watched.is_none() || commit.is_some()) {
                return Err("--base goes with a command to run: sci slow --base <file> --run <command>".into());
            }
            if commit.is_some() && watched.is_none() {
                return Err("--against needs a command to run: sci slow --against <commit> --run <command>".into());
            }
            if let Some(command) = watched {
                if folder(args)?.is_some() {
                    return Err("--run looks at the whole project: no folder with it".into());
                }
                let answer = match &commit {
                    Some(commit) => sci_app::against(&app, &command, commit)?,
                    None => sci_app::ran(&app, &command, all, base.as_deref().map(Path::new))?,
                };
                if json {
                    println!("{answer}");
                } else {
                    print!("{}", if commit.is_some() { show::against(&answer) } else { show::ran(&answer) });
                }
                // The code of the command, as if it ran alone: a CI must see tests that fail.
                let failed = if commit.is_some() { &answer["failed"] } else { &answer["run"]["failed"] };
                return Ok(failed.as_i64().map_or(0, |code| u8::try_from(code).unwrap_or(1).max(1)));
            }
            let answer = sci_app::slow(&app, folder(args)?.as_deref(), all)?;
            if json {
                println!("{answer}");
            } else {
                print!("{}", show::slow(&answer));
            }
            return Ok(0);
        }
        name => {
            let tool = Tool::parse(name).ok_or_else(|| format!("unknown command {name:?}; see sci --help"))?;
            let from = option(&mut args, "--input")?.unwrap_or_else(|| "-".into());
            none(args)?;
            let answer = answer(&app, tool, serde_json::from_str(&read(&from)?)?)?;
            return print(tool, &answer, true);
        }
    };
    let answer = answer(&app, tool, input)?;
    print(tool, &answer, json)
}

/// The project of a server, read before anything is asked.
fn served(app: App) -> App {
    let app = app.patient(PATIENCE);
    let early = app.clone();
    std::thread::spawn(move || {
        early.warm();
        early.attend();
    });
    app
}

fn serve(host: impl sci_mcp::Host) -> Result<(), AnyError> {
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    runtime.block_on(sci_mcp::serve_stdio(host))
}

fn answer(app: &App, tool: Tool, input: Value) -> Result<Value, AnyError> {
    app.run(tool, input).map_err(why)
}

fn why(failure: Failure) -> AnyError {
    match failure {
        Failure::Invocation(why) | Failure::Tool(why) => why.into(),
    }
}

/// 1 when a check found something, so that a script can stop on it.
fn print(tool: Tool, answer: &Value, json: bool) -> Result<u8, AnyError> {
    // Somebody who reads a terminal sees a share beside each line; an agent can open the places.
    let code = ends(tool == Tool::Check && (holds(answer, "alerts") || holds(answer, "broken") || holds(answer, "names")));
    let sorts = tool == Tool::Audit && holds(answer, "problems");
    let agent = sorts && !std::io::stdout().is_terminal();
    let mut out = std::io::stdout().lock();
    if json {
        let mut answer = answer.clone();
        if sorts {
            answer["read_first"] = sci_app::audit::ASK.into();
        }
        writeln!(out, "{answer}")?;
    } else {
        if agent {
            writeln!(out, "{}\n", sci_app::audit::ASK)?;
        }
        write!(out, "{}", show::text(tool, answer))?;
    }
    out.flush()?;
    Ok(code)
}

fn holds(answer: &Value, list: &str) -> bool {
    answer[list].as_array().is_some_and(|l| !l.is_empty())
}
