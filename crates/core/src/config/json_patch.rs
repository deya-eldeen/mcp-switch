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

/// Sets (or with `None`, removes) the value at `path` in a JSON/JSONC
/// document, creating missing parent objects. Comments, formatting and
/// unrelated properties are kept. Each path element is one literal key, so
/// VS Code's dotted setting names (`"chat.tools.global.autoApprove"`) are a
/// single element.
pub fn set_path(text: &str, path: &[&str], value: Option<&Value>) -> Result<String> {
    let base = if text.trim().is_empty() {
        "{}\n".to_owned()
    } else {
        validate(text)?;
        text.to_owned()
    };
    let root = skip_space_comments(&base, 0)?;
    if base.as_bytes().get(root) != Some(&b'{') {
        bail!("Configuration root must be an object");
    }
    let output = set_in(&base, root, path, value)?;
    validate(&output)?;
    Ok(output)
}

/// The value at `path`, or `None` when any key along it is missing.
pub fn read_path(text: &str, path: &[&str]) -> Result<Option<Value>> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let mut current = parse(text)?.context("Configuration is empty")?;
    for key in path {
        match current.get_mut(*key) {
            Some(next) => current = next.take(),
            None => return Ok(None),
        }
    }
    Ok(Some(current))
}

fn set_in(text: &str, object_start: usize, path: &[&str], value: Option<&Value>) -> Result<String> {
    let (key, rest) = path.split_first().context("Empty settings path")?;
    let existing = find_property(text, object_start, key)?;
    if !rest.is_empty() {
        return match (existing, value) {
            (Some(span), _) => {
                if text.as_bytes()[span.value_start] != b'{' {
                    bail!("'{key}' must be an object");
                }
                let updated = set_in(text, span.value_start, rest, value)?;
                // Drop an object that this removal left empty.
                if value.is_none()
                    && updated != text
                    && let Some(span) = find_property(&updated, object_start, key)?
                    && updated[span.value_start + 1..span.value_end - 1]
                        .trim()
                        .is_empty()
                {
                    return remove_property(&updated, object_start, span);
                }
                Ok(updated)
            }
            (None, None) => Ok(text.to_owned()),
            (None, Some(value)) => {
                let nested = rest.iter().rev().fold(
                    value.clone(),
                    |inner, key| serde_json::json!({ *key: inner }),
                );
                insert_property(text, object_start, key, &nested)
            }
        };
    }
    match (existing, value) {
        (Some(span), Some(value)) => {
            let rendered = pretty(
                value,
                &line_indent(text, span.value_start),
                indent_unit(text),
            )?;
            Ok(format!(
                "{}{rendered}{}",
                &text[..span.value_start],
                &text[span.value_end..]
            ))
        }
        (Some(span), None) => remove_property(text, object_start, span),
        (None, Some(value)) => insert_property(text, object_start, key, value),
        (None, None) => Ok(text.to_owned()),
    }
}

/// Adds `key` as the last property of the object at `object_start`, on its
/// own line, indented like its siblings.
fn insert_property(text: &str, object_start: usize, key: &str, value: &Value) -> Result<String> {
    let object_end = matching(text, object_start, b'{', b'}')?;
    let unit = indent_unit(text);
    let key_json = serde_json::to_string(key)?;
    let Some((key_start, value_end)) = last_property(text, object_start)? else {
        let outer = line_indent(text, object_start);
        let indent = format!("{outer}{unit}");
        let property = format!("{key_json}: {}", pretty(value, &indent, unit)?);
        return Ok(format!(
            "{}\n{indent}{property}\n{outer}{}",
            text[..object_end].trim_end(),
            &text[object_end..]
        ));
    };
    let indent = if text[object_start..key_start].contains('\n') {
        line_indent(text, key_start)
    } else {
        format!("{}{unit}", line_indent(text, object_start))
    };
    let property = format!("{key_json}: {}", pretty(value, &indent, unit)?);
    // Keep a trailing comma and an end-of-line comment with the property they
    // belong to.
    let after_value = skip_inline_space(text, value_end);
    let (mut output, cursor) = if text.as_bytes().get(after_value) == Some(&b',') {
        (text[..=after_value].to_owned(), after_value + 1)
    } else {
        (format!("{},", &text[..value_end]), value_end)
    };
    let line_end = text[cursor..]
        .find('\n')
        .map_or(text.len(), |offset| cursor + offset);
    let rest = text[cursor..line_end].trim_start();
    let split = if rest.is_empty() || rest.starts_with("//") {
        line_end
    } else {
        cursor
    };
    output.push_str(&text[cursor..split]);
    output.push('\n');
    output.push_str(&indent);
    output.push_str(&property);
    output.push_str(&text[split..]);
    Ok(output)
}

/// Start of the last property's key and end of its value.
fn last_property(text: &str, object_start: usize) -> Result<Option<(usize, usize)>> {
    Ok(properties(text, object_start)?
        .last()
        .map(|(key_start, _, value_end)| (*key_start, *value_end)))
}

/// `(key start, value start, value end)` of each property of an object.
fn properties(text: &str, object_start: usize) -> Result<Vec<(usize, usize, usize)>> {
    let end = matching(text, object_start, b'{', b'}')?;
    let mut cursor = object_start + 1;
    let mut found = vec![];
    loop {
        cursor = skip_space_comments(text, cursor)?;
        if cursor >= end {
            return Ok(found);
        }
        if text.as_bytes()[cursor] == b',' {
            cursor += 1;
            continue;
        }
        let key_start = cursor;
        cursor = skip_space_comments(text, string_end(text, cursor)?)?;
        if text.as_bytes().get(cursor) != Some(&b':') {
            bail!("Expected ':' after object property");
        }
        let value_start = skip_space_comments(text, cursor + 1)?;
        cursor = skip_value(text, value_start)?;
        found.push((key_start, value_start, cursor));
    }
}

/// Past a `// comment` that ends the current line (up to, not including, the
/// line break), or `cursor` unchanged when there is none.
fn end_of_line_comment(text: &str, cursor: usize) -> usize {
    let after = skip_inline_space(text, cursor);
    if text[after..].starts_with("//") {
        text[after..]
            .find('\n')
            .map_or(text.len(), |offset| after + offset)
    } else {
        cursor
    }
}

fn skip_inline_space(text: &str, mut cursor: usize) -> usize {
    while matches!(text.as_bytes().get(cursor), Some(b' ' | b'\t')) {
        cursor += 1;
    }
    cursor
}

/// The leading whitespace of the line containing `position`.
fn line_indent(text: &str, position: usize) -> String {
    let line_start = text[..position].rfind('\n').map_or(0, |index| index + 1);
    text[line_start..]
        .chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .collect()
}

/// The file's indentation step: a tab, or the first indented line's spaces.
fn indent_unit(text: &str) -> &'static str {
    let first = text.lines().skip(1).find_map(|line| {
        let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
        (indent > 0 && !line.trim().is_empty()).then(|| &line[..indent])
    });
    match first {
        Some(indent) if indent.starts_with('\t') => "\t",
        Some(indent) if indent.len() >= 4 && indent.len() % 4 == 0 => "    ",
        _ => "  ",
    }
}

/// `value` as pretty JSON whose continuation lines start at `indent`.
fn pretty(value: &Value, indent: &str, unit: &str) -> Result<String> {
    use serde::Serialize;
    let mut bytes = vec![];
    let formatter = serde_json::ser::PrettyFormatter::with_indent(unit.as_bytes());
    value.serialize(&mut serde_json::Serializer::with_formatter(
        &mut bytes, formatter,
    ))?;
    let text = String::from_utf8(bytes)?;
    Ok(text.replace('\n', &format!("\n{indent}")))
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
        return remove_property(text, object_start, span);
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

/// `text` without the property at `span`. A property on its own line is
/// removed with its whole line, including an end-of-line comment; when it is
/// the last one, the comma before it goes too, so strict JSON stays valid.
fn remove_property(text: &str, object_start: usize, span: Span) -> Result<String> {
    let object_end = matching(text, object_start, b'{', b'}')?;
    let properties = properties(text, object_start)?;
    let index = properties
        .iter()
        .position(|property| property.1 == span.value_start)
        .context("Property not found")?;
    let (key_start, _, value_end) = properties[index];
    let line_start = text[..key_start].rfind('\n').map_or(0, |i| i + 1);
    let own_line = line_start > object_start && text[line_start..key_start].trim().is_empty();
    let after = skip_inline_space(text, value_end);
    let comma_after = text.as_bytes().get(after) == Some(&b',');
    let property_end = end_of_line_comment(text, if comma_after { after + 1 } else { value_end });
    if properties.len() == 1
        && text[object_start + 1..key_start].trim().is_empty()
        && text[property_end..object_end].trim().is_empty()
    {
        return Ok(format!("{}{}", &text[..=object_start], &text[object_end..]));
    }
    if comma_after || index == 0 {
        let (start, end) = if own_line {
            (line_start, line_end(text, property_end))
        } else if comma_after {
            (key_start, skip_space_comments(text, after + 1)?)
        } else {
            (key_start, property_end)
        };
        return Ok(format!("{}{}", &text[..start], &text[end..]));
    }
    // The last property: drop it and the comma after the previous one.
    let previous_end = properties[index - 1].2;
    let comma = skip_space_comments(text, previous_end)?;
    if text.as_bytes().get(comma) != Some(&b',') {
        bail!("Expected ',' between properties");
    }
    if !own_line || text[previous_end..comma].contains('\n') {
        // A comma on the line below the previous value (or a one-line
        // object): cut from the comma to the end of this property.
        return Ok(format!("{}{}", &text[..comma], &text[property_end..]));
    }
    let mut previous_line_end = line_start - 1;
    if previous_line_end > 0 && text.as_bytes()[previous_line_end - 1] == b'\r' {
        previous_line_end -= 1;
    }
    Ok(format!(
        "{}{}{}",
        &text[..comma],
        &text[comma + 1..previous_line_end.max(comma + 1)],
        &text[property_end..]
    ))
}

/// Just past the line break at or after `cursor`.
fn line_end(text: &str, cursor: usize) -> usize {
    text[cursor..]
        .find('\n')
        .map_or(text.len(), |offset| cursor + offset + 1)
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
            "notes",
            Some(serde_json::json!({"command":"python","args":["mcp_server.py"]})),
        )
        .unwrap();
        assert!(output.contains("// keep this"));
        assert!(output.contains("/* existing */"));
        assert!(output.contains("\"other\""));
        assert!(output.contains("\"notes\""));
        let removed = patch_server(&output, "servers", "notes", None).unwrap();
        assert_eq!(removed, source);
    }

    #[test]
    fn set_path_creates_nested_objects_in_an_empty_file() {
        let output = set_path("", &["permissions", "defaultMode"], Some(&"plan".into())).unwrap();
        assert_eq!(
            output,
            "{\n  \"permissions\": {\n    \"defaultMode\": \"plan\"\n  }\n}\n"
        );
        assert_eq!(
            read_path(&output, &["permissions", "defaultMode"]).unwrap(),
            Some("plan".into())
        );
        assert_eq!(read_path(&output, &["permissions", "allow"]).unwrap(), None);
    }

    #[test]
    fn set_path_inserts_replaces_and_removes_keeping_comments() {
        let source = "{\n  // theme\n  \"workbench.colorTheme\": \"Dark\", // keep me\n  \"permissions\": {\n    \"allow\": [\"Bash(ls *)\"]\n  }\n}\n";
        let added = set_path(
            source,
            &["permissions", "defaultMode"],
            Some(&"acceptEdits".into()),
        )
        .unwrap();
        assert_eq!(
            added,
            "{\n  // theme\n  \"workbench.colorTheme\": \"Dark\", // keep me\n  \"permissions\": {\n    \"allow\": [\"Bash(ls *)\"],\n    \"defaultMode\": \"acceptEdits\"\n  }\n}\n"
        );
        let replaced = set_path(
            &added,
            &["permissions", "allow"],
            Some(&serde_json::json!(["Bash(ls *)", "Read"])),
        )
        .unwrap();
        assert!(replaced.contains(
            "    \"allow\": [\n      \"Bash(ls *)\",\n      \"Read\"\n    ],\n    \"defaultMode\""
        ));
        let removed = set_path(&replaced, &["permissions", "allow"], None).unwrap();
        let removed = set_path(&removed, &["permissions", "defaultMode"], None).unwrap();
        assert_eq!(
            removed,
            "{\n  // theme\n  \"workbench.colorTheme\": \"Dark\" // keep me\n}\n"
        );
        let root_key = set_path(
            source,
            &["chat.tools.global.autoApprove"],
            Some(&true.into()),
        )
        .unwrap();
        assert!(root_key.contains("  },\n  \"chat.tools.global.autoApprove\": true\n}\n"));
        assert_eq!(set_path(source, &["missing", "key"], None).unwrap(), source);
    }

    #[test]
    fn set_path_follows_tabs_trailing_commas_and_end_of_line_comments() {
        let source =
            "{\n\t\"editor.fontSize\": 14, // size\n\t\"files.autoSave\": \"off\", // trailing\n}";
        let output = set_path(
            source,
            &["chat.tools.global.autoApprove"],
            Some(&true.into()),
        )
        .unwrap();
        assert_eq!(
            output,
            "{\n\t\"editor.fontSize\": 14, // size\n\t\"files.autoSave\": \"off\", // trailing\n\t\"chat.tools.global.autoApprove\": true\n}"
        );
        let removed = set_path(&output, &["editor.fontSize"], None).unwrap();
        assert!(removed.starts_with("{\n\t\"files.autoSave\": \"off\", // trailing\n"));
        let removed = set_path(&output, &["files.autoSave"], None).unwrap();
        assert_eq!(
            removed,
            "{\n\t\"editor.fontSize\": 14, // size\n\t\"chat.tools.global.autoApprove\": true\n}"
        );
        let last = set_path("{\n  \"a\": 1,\n  \"b\": 2 // about b\n}", &["b"], None).unwrap();
        assert_eq!(last, "{\n  \"a\": 1\n}");
        assert!(set_path("{\"a\": 1}", &["a", "b"], Some(&true.into())).is_err());
        assert!(set_path("[]", &["a"], Some(&true.into())).is_err());
    }
}
