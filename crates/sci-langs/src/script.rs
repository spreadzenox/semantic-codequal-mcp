//! Scripts whose name does not say their language: their first line does,
//! `#!/usr/bin/env python3`. And the languages that no adapter reads, by their
//! names, so that what is not read can be said.
use sci_uast::Lang;
use std::borrow::Cow;

/// What the first line of a script asks to be run with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Read(Lang),
    /// A language that nothing here reads as code.
    Other(&'static str),
}

/// Whether only the first line of this file can say what it is.
pub fn unsure(path: &str) -> bool {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    !file.is_empty() && !file.contains('.') && super::by_name(file).is_none()
}

/// `#!/usr/bin/env -S uv run --script` asks for Python.
pub fn asked(source: &str) -> Option<Asked> {
    let line = source.trim_start_matches('\u{feff}').strip_prefix("#!")?.lines().next()?;
    // `/usr/bin/env -S LANG=C python3 -u`: the options and the settings of `env` are its own.
    let mut words = line.split_whitespace();
    let mut program = words.next()?;
    if program.rsplit('/').next() == Some("env") {
        program = words.by_ref().map(|w| w.strip_prefix("-S").filter(|w| !w.is_empty()).unwrap_or(w)).find(|w| !w.starts_with('-') && !w.contains('='))?;
    }
    let program = program.rsplit('/').next()?;
    let rest = || words.clone().find(|w| !w.starts_with('-'));
    // `python3.12`, `ruby2.7`, `lua5.4`.
    Some(match program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.') {
        "python" | "pypy" | "pythonw" => Asked::Read(Lang::Python),
        "uv" | "pipx" | "hatch" | "poetry" if rest() == Some("run") => Asked::Read(Lang::Python),
        "node" | "nodejs" => Asked::Read(Lang::JavaScript),
        "deno" | "bun" | "tsx" | "ts-node" => Asked::Read(Lang::TypeScript),
        "ruby" | "jruby" | "rake" => Asked::Read(Lang::Ruby),
        "php" => Asked::Read(Lang::Php),
        "swift" => Asked::Read(Lang::Swift),
        "rust-script" => Asked::Read(Lang::Rust),
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "ash" | "fish" => Asked::Other("Shell"),
        "perl" => Asked::Other("Perl"),
        "pwsh" => Asked::Other("PowerShell"),
        "lua" | "luajit" => Asked::Other("Lua"),
        "Rscript" => Asked::Other("R"),
        "julia" => Asked::Other("Julia"),
        "elixir" | "escript" => Asked::Other("Elixir"),
        "groovy" => Asked::Other("Groovy"),
        "tclsh" | "wish" | "expect" => Asked::Other("Tcl"),
        "osascript" => Asked::Other("AppleScript"),
        _ => return None,
    })
}

/// The path as it would be if its name said its language: for whoever goes by the name.
pub fn told<'a>(path: &'a str, source: &str) -> Cow<'a, str> {
    let end = match asked(source).filter(|_| unsure(path)) {
        Some(Asked::Read(Lang::Python)) => "py",
        Some(Asked::Read(Lang::JavaScript)) => "js",
        Some(Asked::Read(Lang::TypeScript)) => "ts",
        Some(Asked::Read(Lang::Ruby)) => "rb",
        Some(Asked::Read(Lang::Php)) => "php",
        Some(Asked::Read(Lang::Swift)) => "swift",
        Some(Asked::Read(Lang::Rust)) => "rs",
        Some(Asked::Other("Shell")) => "sh",
        _ => return path.into(),
    };
    format!("{path}.{end}").into()
}

/// The language of a file of code that no adapter reads, by its name.
pub fn other(path: &str) -> Option<&'static str> {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let (stem, end) = file.rsplit_once('.')?;
    Some(match end {
        _ if stem.is_empty() => return None,
        "sh" | "bash" | "zsh" | "fish" => "Shell",
        "ps1" | "psm1" => "PowerShell",
        "bat" | "cmd" => "Batch",
        "dart" => "Dart",
        "qml" => "QML",
        "lua" => "Lua",
        "pl" | "pm" => "Perl",
        "r" | "R" => "R",
        "scala" | "sc" => "Scala",
        "groovy" => "Groovy",
        "ex" | "exs" => "Elixir",
        "erl" => "Erlang",
        "hs" => "Haskell",
        "ml" | "mli" => "OCaml",
        "clj" | "cljs" | "cljc" => "Clojure",
        "fs" | "fsx" => "F#",
        "vb" => "Visual Basic",
        "zig" => "Zig",
        "nim" => "Nim",
        "jl" => "Julia",
        "m" | "mm" => "Objective-C",
        "sol" => "Solidity",
        "gd" => "GDScript",
        "cr" => "Crystal",
        "elm" => "Elm",
        "pas" => "Pascal",
        "f90" | "f95" => "Fortran",
        "adb" | "ads" => "Ada",
        "vala" => "Vala",
        "slint" => "Slint",
        "astro" => "Astro",
        "razor" | "cshtml" => "Razor",
        "hlsl" | "hlsli" | "glsl" | "vert" | "frag" | "comp" | "wgsl" | "metal" | "cg" | "shader" => "shaders",
        "S" | "s" | "asm" => "assembly",
        "cu" => "CUDA",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_line_of_a_script_says_its_language() {
        let of = |line: &str| asked(&format!("#!{line}\nrest\n"));
        for line in ["/usr/bin/env python3", "/usr/bin/python", "/usr/bin/env -S uv run --script", "/usr/bin/env -S python3 -u", "/usr/bin/env -Spython3", "/usr/bin/env -S LANG=C python3.12", "/opt/venv/bin/python3.11 -I", " /usr/bin/env python"] {
            assert_eq!(of(line), Some(Asked::Read(Lang::Python)), "{line}");
        }
        assert_eq!(of("/usr/bin/env node"), Some(Asked::Read(Lang::JavaScript)));
        assert_eq!(of("/usr/bin/env -S deno run --allow-net"), Some(Asked::Read(Lang::TypeScript)));
        assert_eq!(of("/usr/bin/env ruby"), Some(Asked::Read(Lang::Ruby)));
        assert_eq!(of("/bin/bash -e"), Some(Asked::Other("Shell")));
        assert_eq!(of("/usr/bin/perl -w"), Some(Asked::Other("Perl")));
        for line in ["", "/usr/bin/env", "/usr/bin/env -S", "/usr/bin/env -S uv pip", "/usr/bin/make -f"] {
            assert_eq!(of(line), None, "{line}");
        }
        assert_eq!(asked("# not a script\n#!/usr/bin/python\n"), None);
    }

    #[test]
    fn a_name_that_says_its_language_is_believed() {
        let python = "#!/usr/bin/env python3\nprint(1)\n";
        assert_eq!(crate::lang_of("bin/tool", python), Some(Lang::Python));
        assert_eq!(crate::lang_of("bin/tool", "print(1)\n"), None);
        assert_eq!(crate::lang_of("bin/tool.txt", python), None);
        assert_eq!(crate::lang_of("bin/tool.rb", python), Some(Lang::Ruby));
        assert_eq!(crate::lang_of("Rakefile", python), Some(Lang::Ruby));
        assert!(unsure("bin/tool") && unsure("LICENSE") && !unsure("Gemfile") && !unsure(".bashrc") && !unsure("a.py"));
        assert_eq!(told("bin/tool", python), "bin/tool.py");
        assert_eq!(told("bin/go", "#!/bin/sh\n"), "bin/go.sh");
        assert_eq!((told("bin/tool", "text\n"), told("a.txt", python)), ("bin/tool".into(), "a.txt".into()));
        assert_eq!((other("lib/main.dart"), other("a.py"), other(".zsh"), other("README")), (Some("Dart"), None, None, None));
        assert_eq!((other("boot.s"), other("entry.S"), other("x.asm")), (Some("assembly"), Some("assembly"), Some("assembly")));
    }
}
