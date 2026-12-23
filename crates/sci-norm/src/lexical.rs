type Token<'a> = (&'static str, &'a str);

/// Python lexical search channel. Newlines inside delimiters or explicit
/// continuations are trivia. Indentation contributes only its transitions.
pub(crate) fn python(source: &str) -> Vec<u8> {
    let bytes = source.as_bytes();
    let mut tokens: Vec<Token<'_>> = Vec::new();
    let mut indents = vec![(0, 0)];
    let mut delimiters = Vec::new();
    let mut logical_start = true;
    let mut offset = 0;
    while offset < bytes.len() {
        if logical_start && delimiters.is_empty() {
            let beginning = offset;
            let (mut width, mut alternate) = (0, 0);
            while let Some(&byte @ (b' ' | b'\t' | 12)) = bytes.get(offset) {
                match byte {
                    b' ' => {
                        width += 1;
                        alternate += 1;
                    }
                    b'\t' => {
                        width = (width / 8 + 1) * 8;
                        alternate += 1;
                    }
                    _ => {
                        width = 0;
                        alternate = 0;
                    }
                }
                offset += 1;
            }
            if bytes
                .get(offset)
                .is_some_and(|byte| !matches!(byte, b'#' | b'\r' | b'\n'))
            {
                if width > indents.last().expect("zero indent").0 {
                    if alternate <= indents.last().expect("zero indent").1 {
                        tokens.push(("invalid_indentation", &source[beginning..offset]));
                    }
                    indents.push((width, alternate));
                    tokens.push(("indent", ""));
                } else {
                    while width < indents.last().expect("zero indent").0 {
                        indents.pop();
                        tokens.push(("dedent", ""));
                    }
                    if (width, alternate) != *indents.last().expect("zero indent") {
                        tokens.push(("invalid_indentation", &source[beginning..offset]));
                    }
                }
                logical_start = false;
            }
        }
        let Some(&byte) = bytes.get(offset) else {
            break;
        };
        let start = offset;
        offset += 1;
        match byte {
            b' ' | b'\t' | 12 => {}
            b'\r' | b'\n' => {
                if byte == b'\r' && bytes.get(offset) == Some(&b'\n') {
                    offset += 1;
                }
                if delimiters.is_empty() && !logical_start {
                    tokens.push(("newline", ""));
                    logical_start = true;
                }
            }
            b'\\' if matches!(bytes.get(offset), Some(b'\r' | b'\n')) => {
                if bytes.get(offset) == Some(&b'\r') {
                    offset += 1;
                }
                if bytes.get(offset) == Some(&b'\n') {
                    offset += 1;
                }
            }
            b'#' => {
                while bytes
                    .get(offset)
                    .is_some_and(|b| !matches!(b, b'\r' | b'\n'))
                {
                    offset += 1;
                }
                let comment = &source[start..offset];
                let directive = comment[1..].trim_start();
                if (start == 0 && directive.starts_with('!'))
                    || (!source[..start].trim_end().contains('\n') && directive.contains("coding"))
                    || [
                        "type:", "noqa", "fmt:", "pyright:", "pylint:", "ruff:", "pragma:",
                    ]
                    .iter()
                    .any(|prefix| directive.starts_with(prefix))
                {
                    tokens.push(("directive", directive));
                }
            }
            b'\'' | b'"' => {
                offset = string_end(bytes, start);
                tokens.push(("string", &source[start..offset]));
            }
            byte if byte.is_ascii_digit()
                || (byte == b'.' && bytes.get(offset).is_some_and(u8::is_ascii_digit)) =>
            {
                offset = number_end(bytes, start);
                tokens.push(("number", &source[start..offset]));
            }
            b'A'..=b'Z' | b'a'..=b'z' | b'_' | 128..=255 => {
                // Step by characters so every recorded range is a UTF-8 slice.
                offset = start;
                for ch in source[start..].chars() {
                    if !(ch.is_alphanumeric()
                        || ch == '_'
                        || (!ch.is_ascii() && !ch.is_whitespace() && !ch.is_ascii_punctuation()))
                    {
                        break;
                    }
                    offset += ch.len_utf8();
                }
                if offset == start {
                    offset += source[start..]
                        .chars()
                        .next()
                        .expect("nonempty source")
                        .len_utf8();
                }
                let word = &source[start..offset];
                if matches!(
                    word.to_ascii_lowercase().as_str(),
                    "r" | "b" | "u" | "f" | "br" | "rb" | "fr" | "rf"
                ) && matches!(bytes.get(offset), Some(b'\'' | b'"'))
                {
                    offset = string_end(bytes, offset);
                    tokens.push(("string", &source[start..offset]));
                } else {
                    tokens.push(("name", word));
                }
            }
            _ => {
                match byte {
                    b'(' => delimiters.push(b')'),
                    b'[' => delimiters.push(b']'),
                    b'{' => delimiters.push(b'}'),
                    _ if delimiters.last() == Some(&byte) => {
                        delimiters.pop();
                    }
                    _ => {}
                }
                for operator in [
                    "**=", "//=", "<<=", ">>=", "...", "==", "!=", "<=", ">=", ":=", "->", "**",
                    "//", "<<", ">>", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "@=",
                ] {
                    if source[start..].starts_with(operator) {
                        offset = start + operator.len();
                        break;
                    }
                }
                tokens.push(("punctuation", &source[start..offset]));
            }
        }
    }
    if !logical_start && delimiters.is_empty() {
        tokens.push(("newline", ""));
    }
    for _ in 1..indents.len() {
        tokens.push(("dedent", ""));
    }
    serde_json::to_vec(&tokens).expect("serializable tokens")
}

fn number_end(bytes: &[u8], start: usize) -> usize {
    let digits = |mut at: usize, radix| {
        while bytes
            .get(at)
            .is_some_and(|byte| *byte == b'_' || char::from(*byte).is_digit(radix))
        {
            at += 1;
        }
        at
    };
    if bytes[start] == b'0' {
        let radix = match bytes.get(start + 1) {
            Some(b'x' | b'X') => Some(16),
            Some(b'o' | b'O') => Some(8),
            Some(b'b' | b'B') => Some(2),
            _ => None,
        };
        if let Some(radix) = radix {
            return digits(start + 2, radix);
        }
    }
    let mut end = digits(start, 10);
    if bytes.get(end) == Some(&b'.') {
        end = digits(end + 1, 10);
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let mut exponent = end + 1;
        if matches!(bytes.get(exponent), Some(b'+' | b'-')) {
            exponent += 1;
        }
        if bytes.get(exponent).is_some_and(u8::is_ascii_digit) {
            end = digits(exponent, 10);
        }
    }
    if matches!(bytes.get(end), Some(b'j' | b'J')) {
        end += 1;
    }
    end
}

fn string_end(bytes: &[u8], quote_at: usize) -> usize {
    let quote = bytes[quote_at];
    let triple = bytes.get(quote_at..quote_at + 3) == Some(&[quote; 3]);
    let width = if triple { 3 } else { 1 };
    let mut cursor = quote_at + width;
    while cursor < bytes.len() {
        if bytes[cursor] == b'\\' {
            cursor = (cursor + 2).min(bytes.len());
        } else if bytes[cursor] == quote
            && (!triple || bytes.get(cursor..cursor + 3) == Some(&[quote; 3]))
        {
            return cursor + width;
        } else {
            cursor += 1;
        }
    }
    cursor
}

pub(crate) fn header(lexical: &str) -> serde_json::Value {
    let tokens: Vec<(String, String)> = serde_json::from_str(lexical).expect("serializable tokens");
    if !matches!(
        tokens.first().map(|(_, text)| text.as_str()),
        Some("def" | "class" | "async")
    ) {
        return serde_json::Value::Null;
    }
    let mut depth = 0usize;
    for (index, (_, text)) in tokens.iter().enumerate() {
        match text.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            ":" if depth == 0 => {
                let statement: Vec<_> = tokens[index + 1..]
                    .iter()
                    .skip_while(|(kind, _)| {
                        matches!(kind.as_str(), "newline" | "indent" | "directive")
                    })
                    .take_while(|(kind, text)| kind != "newline" && text != ";")
                    .collect();
                let doc = (statement.iter().any(|(kind, _)| kind == "string")
                    && statement.iter().all(|(kind, text)| {
                        kind == "string" || matches!(text.as_str(), "(" | ")")
                    }))
                .then_some(statement);
                return serde_json::json!([&tokens[..=index], doc]);
            }
            _ => {}
        }
    }
    serde_json::json!(tokens)
}
