//! Source-file exclusions. Metrics use byte lengths and lexical token estimates.
//!
//! Exclusion runs before lowering. Path rules cover vendored/generated folders
//! and minified/bundled filenames. Confirmed bundle bootstraps are detected on
//! a compacted token stream where comments and literals are removed. Declaration
//! files (`.d.ts`, `.d.mts`, `.d.cts`) outside excluded paths are preserved for
//! type consumers and return `None` here.
#[derive(Debug, Clone, PartialEq)]
pub struct ExclusionInfo {
    pub reason: String,
    pub bytes: usize,
    pub max_line_bytes: usize,
    pub whitespace_ratio: f64,
    pub median_tokens_per_line: f64,
}

pub(crate) fn declaration(path: &str) -> bool {
    [".d.ts", ".d.mts", ".d.cts"]
        .iter()
        .any(|suffix| path.ends_with(suffix))
}

fn path_reason(path: &str) -> Option<String> {
    if let Some(segment) = path
        .split(['/', '\\'])
        .find(|s| matches!(*s, "node_modules" | "build" | "dist" | "vendor"))
    {
        return Some(format!("excluded path segment `{segment}`"));
    }
    for ext in [".js", ".mjs", ".cjs"] {
        if let Some(base) = path.strip_suffix(ext) {
            if base.ends_with(".min") {
                return Some("minified filename".into());
            }
            if base.ends_with(".bundle") {
                return Some("bundle filename".into());
            }
        }
    }
    None
}

fn bootstrap(code: &str) -> Option<&'static str> {
    if code.contains("__webpack_require__") || code.contains("webpackChunk") {
        Some("webpack bootstrap")
    } else if code.contains("parcelRequire") {
        Some("Parcel bootstrap")
    } else if code.contains("__toCommonJS") || code.contains("__commonJS") {
        Some("esbuild bootstrap")
    } else if code.contains("(function(){functionr(e,n,t)") {
        Some("Browserify bootstrap")
    } else if code.contains("System.register") {
        Some("SystemJS bootstrap")
    } else if code.contains("__vitePreload")
        || code.contains("__vite__mapDeps")
        || (code.contains("relList.supports(")
            && code.contains("querySelectorAll(")
            && code.contains("MutationObserver("))
    {
        Some("Vite bootstrap")
    } else if (code.contains("(function(global,factory)") && code.contains("factory("))
        || ((code.contains("(function(exports)") || code.contains("(function(exports,"))
            && (code.contains("Object.defineProperty(exports,") || code.contains("returnexports")))
        || code.contains("functiongetDefaultExportFromCjs(")
        || code.contains("functiongetAugmentedNamespace(")
    {
        Some("Rollup bootstrap")
    } else {
        None
    }
}

/// Count literal payloads as a single token and exclude their bytes and comments
/// from the whitespace denominator. Blank lines count toward the median.
pub fn classify_exclusion(path: &str, source: &str) -> Option<ExclusionInfo> {
    let path = path.to_ascii_lowercase();
    let reason = path_reason(&path);
    if reason.is_none() && declaration(&path) {
        return None;
    }
    let mut compact = String::new();
    let mut quote = None;
    let mut escaped = false;
    let mut block = false;
    let mut counts = Vec::new();
    let (mut spaces, mut total, mut max_line) = (0usize, 0usize, 0usize);
    for line in source.split_terminator('\n') {
        max_line = max_line.max(line.len());
        let mut chars = line.chars().peekable();
        let mut word = false;
        let mut tokens = 0;
        while let Some(c) = chars.next() {
            if block {
                if c == '*' && chars.next_if_eq(&'/').is_some() {
                    block = false
                }
                continue;
            }
            if let Some(q) = quote {
                if escaped {
                    escaped = false
                } else if c == '\\' {
                    escaped = true
                } else if c == q {
                    quote = None
                }
                continue;
            }
            if c == '/' && chars.peek() == Some(&'/') {
                break;
            }
            if c == '/' && chars.next_if_eq(&'*').is_some() {
                block = true;
                word = false;
                continue;
            }
            if matches!(c, '\'' | '"' | '`') {
                quote = Some(c);
                word = false;
                tokens += 1;
                compact.push('#');
                continue;
            }
            total += c.len_utf8();
            if c.is_whitespace() {
                spaces += c.len_utf8();
                word = false;
                continue;
            }
            compact.push(c);
            let ident = c.is_alphanumeric() || matches!(c, '_' | '$');
            tokens += usize::from(!word || !ident);
            word = ident;
        }
        escaped = false;
        counts.push(tokens);
        if quote.is_none() && !block {
            spaces += 1;
            total += 1
        }
    }
    if !source.ends_with('\n') && quote.is_none() && !block && total > 0 {
        spaces -= 1;
        total -= 1
    }
    let whitespace_ratio = spaces as f64 / total.max(1) as f64;
    counts.sort_unstable();
    let median_tokens_per_line = if counts.is_empty() {
        0.0
    } else {
        (counts[counts.len() / 2] + counts[(counts.len() - 1) / 2]) as f64 / 2.0
    };
    let reason = reason
        .or_else(|| bootstrap(&compact).map(str::to_owned))
        .or_else(|| {
            (source.len() >= 32768
                && max_line > 8192
                && whitespace_ratio < 0.05
                && median_tokens_per_line > 1000.)
                .then_some("minified token density".into())
        })?;
    Some(ExclusionInfo {
        reason,
        bytes: source.len(),
        max_line_bytes: max_line,
        whitespace_ratio,
        median_tokens_per_line,
    })
}
