//! Direct Go requirements, excluding indirect and ambiguous declarations.

pub struct Dependency {
    pub name: String,
    pub line: u32,
}

pub fn requirements(text: &str) -> Vec<Dependency> {
    let mut block = false;
    let mut out = Vec::new();
    for (line, text) in text.lines().enumerate() {
        let text = text.trim();
        if text == "require (" {
            block = true;
            continue;
        }
        if block && text == ")" {
            block = false;
            continue;
        }
        if text.contains("// indirect") {
            continue;
        }
        let declaration = if let Some(rest) = text.strip_prefix("require ") {
            rest
        } else if block {
            text
        } else {
            continue;
        };
        let mut parts = declaration.split_whitespace();
        let (Some(name), Some(version)) = (parts.next(), parts.next()) else {
            continue;
        };
        if !name.contains('/') || !version.starts_with('v') || name.starts_with('"') {
            continue;
        }
        out.push(Dependency {
            name: name.into(),
            line: line as u32 + 1,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::requirements;
    #[test]
    fn direct_requirements_only() {
        let deps = requirements("module example.com/x\nrequire (\n example.com/direct v1.2.3\n example.com/indirect v1.0.0 // indirect\n)\nrequire example.com/other v0.1.0\n");
        assert_eq!(
            deps.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
            ["example.com/direct", "example.com/other"]
        );
    }
}
