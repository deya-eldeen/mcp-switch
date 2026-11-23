use anyhow::{Context, Result, bail};
use serde_json::Value;

#[derive(Debug, Clone, Copy)]
struct Span {
    value_start: usize,
    value_end: usize,
}

pub fn patch_server(
    text: &str,
    root_key: &str,
    name: &str,
    value: Option<Value>,
) -> Result<String> {
    if text.trim().is_empty() {
        let root = serde_json::json!({ root_key: value.map(|v| serde_json::json!({name: v})).unwrap_or_else(|| serde_json::json!({})) });
        return Ok(format!("{}\n", serde_json::to_string_pretty(&root)?));
    }
    validate(text)?;
    let root_start = text
        .find('{')
        .context("Configuration root must be an object")?;
    let base = if find_property(text, root_start, root_key)?.is_some() {
        text.to_owned()
    } else {
        patch_property(text, root_start, root_key, Some("{}".into()), 0)?
    };
    let root_start = base.find('{').unwrap();
    let servers_start = find_property(&base, root_start, root_key)?
        .context("Server map is missing")?
        .value_start;
    if base.as_bytes()[servers_start] != b'{' {
        bail!("'{root_key}' must be an object");
    }
    let output = patch_property(
        &base,
        servers_start,
        name,
        value
            .map(|v| serde_json::to_string_pretty(&v))
            .transpose()?,
        4,
    )?;
    validate(&output)?;
    Ok(output)
}

pub fn read_server(text: &str, root_key: &str, name: &str) -> Result<Option<Value>> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let root = parse(text)?.context("Configuration is empty")?;
    Ok(root
        .get(root_key)
        .and_then(Value::as_object)
        .and_then(|servers| servers.get(name))
        .cloned())
}

pub fn parse(text: &str) -> Result<Option<Value>> {
    jsonc_parser::parse_to_serde_value(
        text,
        &jsonc_parser::ParseOptions {
            allow_trailing_commas: true,
            ..Default::default()
        },
    )
    .map_err(|error| anyhow::anyhow!("JSON error: {error}"))
}

fn validate(text: &str) -> Result<()> {
    parse(text)?.context("Configuration root must be an object")?;
    Ok(())
}

fn patch_property(
    text: &str,
    object_start: usize,
    key: &str,
    value: Option<String>,
    indent: usize,
) -> Result<String> {
    let existing = find_property(text, object_start, key)?;
    let object_end = matching(text, object_start, b'{', b'}')?;
    if let Some(span) = existing {
        if let Some(value) = value {
            let mut output = String::with_capacity(text.len() + value.len());
            output.push_str(&text[..span.value_start]);
            output.push_str(&indent_multiline(&value, indent));
            output.push_str(&text[span.value_end..]);
            return Ok(output);
        }
        let (start, end) = removal_span(text, object_start, object_end, span);
        return Ok(format!("{}{}", &text[..start], &text[end..]));
    }
    let Some(value) = value else {
        return Ok(text.into());
    };
    let key_json = serde_json::to_string(key)?;
    let insertion = if object_has_properties(text, object_start)? {
        format!(
            ",\n{:indent$}{key_json}: {}",
            "",
            indent_multiline(&value, indent + 2),
            indent = indent
        )
    } else {
        format!(
            "\n{:indent$}{key_json}: {}\n{:close$}",
            "",
            indent_multiline(&value, indent + 2),
            "",
            indent = indent + 2,
            close = indent.saturating_sub(2)
        )
    };
    Ok(format!(
        "{}{}{}",
        &text[..object_end],
        insertion,
        &text[object_end..]
    ))
}

fn indent_multiline(value: &str, indent: usize) -> String {
    value
        .lines()
        .enumerate()
        .map(|(index, line)| {
            if index == 0 {
                line.into()
            } else {
                format!("{:indent$}{line}", "", indent = indent)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn removal_span(text: &str, object_start: usize, object_end: usize, span: Span) -> (usize, usize) {
    let bytes = text.as_bytes();
    let mut start = span.value_start;
    while start > object_start && !matches!(bytes[start - 1], b',' | b'{') {
        start -= 1;
    }
    if start > object_start && bytes[start - 1] == b',' {
        return (start - 1, span.value_end);
    }
    start = span.value_start;
    while start > object_start && !matches!(bytes[start - 1], b':') {
        start -= 1;
    }
    while start > object_start && !matches!(bytes[start - 1], b'{') {
        start -= 1;
    }
    let mut end = span.value_end;
    let mut cursor = skip_space_comments(text, end).unwrap_or(end);
    if cursor < object_end && bytes[cursor] == b',' {
        cursor += 1;
        while cursor < object_end && matches!(bytes[cursor], b' ' | b'\t' | b'\r' | b'\n') {
            cursor += 1;
        }
        end = cursor;
    }
    (start, end)
}

fn find_property(text: &str, object_start: usize, wanted: &str) -> Result<Option<Span>> {
    if text.as_bytes().get(object_start) != Some(&b'{') {
        bail!("Expected an object");
    }
    let end = matching(text, object_start, b'{', b'}')?;
    let mut cursor = object_start + 1;
    loop {
        cursor = skip_space_comments(text, cursor)?;
        if cursor >= end {
            return Ok(None);
        }
        if text.as_bytes()[cursor] == b',' {
            cursor += 1;
            continue;
        }
        let key_end = string_end(text, cursor)?;
        let key: String = serde_json::from_str(&text[cursor..key_end])?;
        cursor = skip_space_comments(text, key_end)?;
        if text.as_bytes().get(cursor) != Some(&b':') {
            bail!("Expected ':' after object property");
        }
        cursor = skip_space_comments(text, cursor + 1)?;
        let value_start = cursor;
        cursor = skip_value(text, cursor)?;
        if key == wanted {
            return Ok(Some(Span {
                value_start,
                value_end: cursor,
            }));
        }
    }
}

fn object_has_properties(text: &str, start: usize) -> Result<bool> {
    let cursor = skip_space_comments(text, start + 1)?;
    Ok(text
        .as_bytes()
        .get(cursor)
        .is_some_and(|byte| *byte != b'}'))
}

fn skip_value(text: &str, start: usize) -> Result<usize> {
    match text.as_bytes().get(start).copied() {
        Some(b'"') => string_end(text, start),
        Some(b'{') => Ok(matching(text, start, b'{', b'}')? + 1),
        Some(b'[') => Ok(matching(text, start, b'[', b']')? + 1),
        Some(_) => {
            let mut end = start;
            while end < text.len()
                && !matches!(
                    text.as_bytes()[end],
                    b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n' | b'/'
                )
            {
                end += 1;
            }
            Ok(end)
        }
        None => bail!("Missing property value"),
    }
}

fn matching(text: &str, start: usize, open: u8, close: u8) -> Result<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut cursor = start;
    while cursor < text.len() {
        match bytes[cursor] {
            b'"' => {
                cursor = string_end(text, cursor)?;
                continue;
            }
            b'/' if bytes.get(cursor + 1) == Some(&b'/') => {
                cursor += 2;
                while cursor < text.len() && bytes[cursor] != b'\n' {
                    cursor += 1;
                }
                continue;
            }
            b'/' if bytes.get(cursor + 1) == Some(&b'*') => {
                cursor += 2;
                while cursor + 1 < text.len() && &bytes[cursor..cursor + 2] != b"*/" {
                    cursor += 1;
                }
                cursor += 2;
                continue;
            }
            byte if byte == open => depth += 1,
            byte if byte == close => {
                depth -= 1;
                if depth == 0 {
                    return Ok(cursor);
                }
            }
            _ => {}
        }
        cursor += 1;
    }
    bail!("Unclosed object or array")
}

fn string_end(text: &str, start: usize) -> Result<usize> {
    if text.as_bytes().get(start) != Some(&b'"') {
        bail!("Expected a quoted property name");
    }
    let bytes = text.as_bytes();
    let mut cursor = start + 1;
    while cursor < text.len() {
        match bytes[cursor] {
            b'\\' => cursor += 2,
            b'"' => return Ok(cursor + 1),
            _ => cursor += 1,
        }
    }
    bail!("Unclosed string")
}

fn skip_space_comments(text: &str, mut cursor: usize) -> Result<usize> {
    let bytes = text.as_bytes();
    loop {
        while cursor < text.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if bytes.get(cursor) == Some(&b'/') && bytes.get(cursor + 1) == Some(&b'/') {
            cursor += 2;
            while cursor < text.len() && bytes[cursor] != b'\n' {
                cursor += 1;
            }
        } else if bytes.get(cursor) == Some(&b'/') && bytes.get(cursor + 1) == Some(&b'*') {
            cursor += 2;
            while cursor + 1 < text.len() && &bytes[cursor..cursor + 2] != b"*/" {
                cursor += 1;
            }
            if cursor + 1 >= text.len() {
                bail!("Unclosed comment");
            }
            cursor += 2;
        } else {
            return Ok(cursor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_comments_and_unrelated_settings() {
        let source = "{\n  // keep this\n  \"inputs\": [],\n  \"servers\": {\n    /* existing */\n    \"other\": { \"command\": \"other\" }\n  }\n}\n";
        let output = patch_server(
            source,
            "servers",
            "jellyfish",
            Some(serde_json::json!({"command":"python","args":["mcp_server.py"]})),
        )
        .unwrap();
        assert!(output.contains("// keep this"));
        assert!(output.contains("/* existing */"));
        assert!(output.contains("\"other\""));
        assert!(output.contains("\"jellyfish\""));
        let removed = patch_server(&output, "servers", "jellyfish", None).unwrap();
        assert_eq!(removed, source);
    }
}
