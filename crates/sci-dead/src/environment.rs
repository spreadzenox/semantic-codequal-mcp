//! Literal environment reads whose names have no other repository mentions.

/// Each read in the line: where it stands, the name, and whether the name
/// stops at `_`, which makes it a prefix and not a name.
pub fn reads(line: &str) -> Vec<(usize, &str, bool)> {
    let shown = line.trim_start();
    if shown.starts_with('#') || shown.starts_with("//") || shown.starts_with('*') {
        return Vec::new();
    }
    let mut out: Vec<(usize, &str, bool)> = Vec::new();
    for prefix in [
        "os.getenv(",
        "os.environ.get(",
        "process.env.",
        "std::env::var(",
        "env::var(",
        "os.Getenv(",
        "getenv(",
        "ENV.fetch(",
        "ENV[",
    ] {
        for (at, _) in line.match_indices(prefix) {
            let rest = line[at + prefix.len()..].trim_start();
            let rest = if prefix == "process.env." {
                rest
            } else if let Some(rest) = rest.strip_prefix(['\'', '"']) {
                rest
            } else {
                continue;
            };
            let length = rest
                .bytes()
                .take_while(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_')
                .count();
            let name = &rest[..length];
            if name.len() < 4 || !name.as_bytes()[0].is_ascii_uppercase() {
                continue;
            }
            // A name that stops at `_`, with no name after it, is a prefix:
            // what follows it is no name (`NEXT_PUBLIC_…`, `PREFIX_*`).
            let is_prefix = name.ends_with('_')
                && rest[length..].chars().next().is_none_or(|c| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'));
            // Set for what is started from here, not read.
            let after = rest[length..].trim_start_matches(['\'', '"', ']']).trim_start();
            if prefix == "process.env." && after.starts_with('=') || prefix == "ENV[" && after.starts_with('=') && !after.starts_with("==") {
                continue;
            }
            if matches!(
                name,
                "PATH"
                    | "HOME"
                    | "USER"
                    | "SHELL"
                    | "TERM"
                    | "LANG"
                    | "TMPDIR"
                    | "TEMP"
                    | "TMP"
                    | "PORT"
                    | "HOST"
                    | "PWD"
                    | "LOGNAME"
                    | "EDITOR"
                    | "PAGER"
                    | "DISPLAY"
                    | "SHLVL"
                    | "COLORTERM"
                    | "NO_COLOR"
                    | "FORCE_COLOR"
                    | "COLUMNS"
                    | "LINES"
                    | "TERM_PROGRAM"
                    | "WAYLAND_DISPLAY"
                    | "DEBUG"
                    | "NODE_ENV"
                    | "INIT_CWD"
                    | "APPDATA"
                    | "LOCALAPPDATA"
                    | "PROGRAMDATA"
                    | "USERPROFILE"
                    | "USERNAME"
                    | "COMPUTERNAME"
                    | "SYSTEMROOT"
                    | "WINDIR"
                    | "COMSPEC"
                    | "PATHEXT"
                    | "HOSTNAME"
                    | "VIRTUAL_ENV"
                    | "PYTHONPATH"
                    | "GOPATH"
                    | "GOCACHE"
                    | "OUT_DIR"
                    | "TARGET"
                    | "PROFILE"
                    | "NOTIFY_SOCKET"
                    | "INVOCATION_ID"
                    | "LISTEN_FDS"
                    | "LISTEN_PID"
                    | "KUBERNETES_SERVICE_HOST"
                    | "CLAUDECODE"
            ) || ["XDG_", "GITHUB_", "CI_", "CARGO_", "npm_", "RUNNER_", "VERCEL_", "AWS_", "GOOGLE_", "AZURE_", "SSH_", "DBUS_", "LC_", "WSL_", "MSYS", "HTTP_", "HTTPS_", "SYSTEMD_", "OTEL_", "SLURM_", "CUDA_", "HF_", "LD_", "DYLD_", "GIT_", "RAILS_", "RACK_", "PG", "OPENAI_", "ANTHROPIC_"].iter().any(|p| name.starts_with(p)) {
                continue;
            }
            // `os.getenv(` holds `getenv(`: one read.
            if out.iter().any(|(from, known, _)| *known == name && at.abs_diff(*from) < prefix.len() + 4) {
                continue;
            }
            out.push((at, name, is_prefix));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::reads;

    fn names(line: &str) -> Vec<(&str, bool)> {
        reads(line).into_iter().map(|(_, name, prefix)| (name, prefix)).collect()
    }

    #[test]
    fn literal_reads_only() {
        assert_eq!(names("value = os.getenv('SERVICE_URL')"), [("SERVICE_URL", false)]);
        assert_eq!(names("const x = process.env.SERVICE_TOKEN"), [("SERVICE_TOKEN", false)]);
        assert!(reads("process.env.SERVICE_TOKEN = value").is_empty());
        assert!(reads("ENV['SPEC_CACHE'] = File.join(folder, 'spec')").is_empty());
        assert_eq!(names("run if ENV['SPEC_CACHE'] == '1'"), [("SPEC_CACHE", false)]);
        assert!(reads("os.getenv(name)").is_empty());
        assert!(reads("// os.getenv('SERVICE_TOKEN')").is_empty());
        // A name that stops at `_` is a prefix, never a name of its own.
        assert_eq!(names("const x = process.env.MYAPP_…"), [("MYAPP_", true)]);
        assert_eq!(names("value = os.getenv(\"MYAPI_\" + suffix)"), [("MYAPI_", true)]);
        assert_eq!(names("const x = process.env.MYAPP_API_BASE"), [("MYAPP_API_BASE", false)]);
    }
}
