use super::*;

fn mapped(s: &str, marker: &str) -> Result<Option<String>, SqlError> {
    let Some((_, tail)) = s.split_once(marker) else {
        return Ok(None);
    };
    let value = tail
        .trim_start()
        .strip_prefix('(')
        .and_then(|v| v.trim_start().strip_prefix('"'))
        .and_then(|s| s.split_once('"'))
        .ok_or(SqlError::Unsupported)?;
    if !value.1.trim_start().starts_with(')') || value.0.contains('\\') {
        return Err(SqlError::Unsupported);
    }
    Ok(Some(value.0.into()))
}
pub fn extract(schema: &mut Schema, text: &str, span: Span) -> Result<(), SqlError> {
    if text.len() > 524288 {
        return Err(SqlError::Budget);
    }
    let mut active = None;
    let mut model = Model::default();
    // Braces can share a line with a field. Do not interpret comments or
    // attribute-like text inside a default string as declarations.
    let mut source = String::new();
    for line in text.lines() {
        let mut quoted = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '/' if !quoted && chars.peek() == Some(&'/') => break,
                '"' => {
                    quoted = !quoted;
                    source.push(c)
                }
                '\\' if quoted => {
                    source.push(c);
                    source.push(chars.next().ok_or(SqlError::Unsupported)?)
                }
                '{' if !quoted => source.push_str("{\n"),
                '}' if !quoted => source.push_str("\n}\n"),
                _ => source.push(c),
            }
        }
        if quoted {
            return Err(SqlError::Unsupported);
        }
        source.push('\n');
    }
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if active.is_none() {
            if let Some(rest) = line.strip_prefix("model ") {
                let (name, tail) = rest.split_once('{').ok_or(SqlError::Unsupported)?;
                if !tail.trim().is_empty() {
                    return Err(SqlError::Unsupported);
                }
                active = Some(name.trim().to_owned());
            }
            continue;
        }
        if line == "}" {
            std::mem::take(&mut model).finish(
                schema,
                TableId {
                    namespace: String::new(),
                    name: active.take().unwrap(),
                },
                &span,
            );
        } else if line.starts_with("@@map") {
            active = mapped(line, "@@map")?;
        } else if line.starts_with("@@") {
            let kind = line.split('(').next().unwrap().trim();
            if !matches!(kind, "@@index" | "@@unique" | "@@id")
                || line.contains("type:")
                || line.contains("where:")
            {
                model.incomplete = true;
                continue;
            }
            let list = line
                .split_once('[')
                .and_then(|(_, s)| s.split_once(']'))
                .ok_or(SqlError::Unsupported)?
                .0;
            model.keys.push((
                list.split(',').map(|s| s.trim().into()).collect(),
                kind != "@@index",
                kind == "@@id",
            ))
        } else {
            let mut words = line.split_whitespace();
            let name = words.next().unwrap();
            let ty = words.next().ok_or(SqlError::Unsupported)?;
            if ty.ends_with("[]") || line.contains("@relation(") {
                continue;
            }
            let flags: Vec<_> = line
                .split('"')
                .step_by(2)
                .flat_map(str::split_whitespace)
                .map(|s| s.split('(').next().unwrap())
                .collect();
            model.column(
                name,
                mapped(line, "@map")?,
                flags.contains(&"@id"),
                false,
                flags.contains(&"@unique"),
            )
        }
    }
    if active.is_some() {
        return Err(SqlError::Parse("unclosed model".into()));
    }
    Ok(())
}
