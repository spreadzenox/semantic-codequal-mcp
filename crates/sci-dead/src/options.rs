//! Literal long option names, as written in command lines and documentation.

pub fn names(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("--").filter_map(|(at, _)| {
        let rest = &text[at + 2..];
        let len = rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            .count();
        let name = &rest[..len];
        (name.len() >= 3 && name.as_bytes()[0].is_ascii_alphabetic())
            .then_some(&text[at..at + 2 + len])
    })
}

pub fn reads(line: &str) -> Vec<&str> {
    let text = line.trim_start();
    if text.starts_with('#') || text.starts_with("//") || text.starts_with('*') {
        return Vec::new();
    }
    if !["argv", "env::args", "os.Args", "ARGV"]
        .iter()
        .any(|marker| text.contains(marker))
    {
        return Vec::new();
    }
    // Given to what is started from here, not read.
    if ["ARGV.unshift", "ARGV.push", "ARGV.concat", "ARGV <<", "argv.append(", "argv.extend(", "argv.insert(", "argv.push(", "argv.unshift("].iter().any(|m| text.contains(m)) {
        return Vec::new();
    }
    names(text)
        .filter(|name| text.contains(&format!("\"{name}\"")) || text.contains(&format!("'{name}'")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{names, reads};
    #[test]
    fn literal_flags() {
        assert_eq!(
            names("--one --other-thing").collect::<Vec<_>>(),
            ["--one", "--other-thing"]
        );
        assert_eq!(reads("if '--force' in sys.argv:"), ["--force"]);
        assert!(reads("ARGV.unshift('--config', path)").is_empty());
        assert!(reads("# '--force' in sys.argv").is_empty());
    }
}
