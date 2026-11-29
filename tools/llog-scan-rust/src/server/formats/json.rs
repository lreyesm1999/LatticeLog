//! JSON with object members in document order and numbers kept as their source text.
use super::*;

/// JSON with object members in document order (duplicates kept) and numbers as their source text.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    /// A whole JSON text (only whitespace after the value).
    pub fn parse_document(text: &[u8]) -> std::result::Result<Self, String> {
        let text = text.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(text);
        let (value, end) = Self::parse(text, 128)?;
        if text[end..].iter().all(u8::is_ascii_whitespace) {
            Ok(value)
        } else {
            Err(format!(
                "unexpected text after the JSON value at byte {end}"
            ))
        }
    }

    pub fn string(text: &str) -> Self {
        Self::String(text.to_owned())
    }

    /// The first member named `key` of an object.
    pub fn field(&self, key: &str) -> Option<&Json> {
        self.get(key)
    }

    /// Replaces the first member named `key`, or appends it. False when this is not an object.
    pub fn set(&mut self, key: &str, value: Json) -> bool {
        let Json::Object(fields) = self else {
            return false;
        };
        match fields.iter_mut().find(|(k, _)| k == key) {
            Some((_, slot)) => *slot = value,
            None => fields.push((key.to_owned(), value)),
        }
        true
    }

    pub fn field_mut(&mut self, key: &str) -> Option<&mut Json> {
        match self {
            Json::Object(fields) => fields.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Removes every member named `key`; returns the first one removed.
    pub fn remove_field(&mut self, key: &str) -> Option<Json> {
        let Json::Object(fields) = self else {
            return None;
        };
        let position = fields.iter().position(|(k, _)| k == key)?;
        let removed = fields.remove(position).1;
        fields.retain(|(k, _)| k != key);
        Some(removed)
    }

    /// Indented with two spaces, members in their order, numbers as written.
    pub fn to_pretty(&self) -> String {
        let mut out = String::new();
        self.write_pretty(&mut out, 0);
        out
    }

    pub(super) fn write_pretty(&self, out: &mut String, depth: usize) {
        let pad = |out: &mut String, depth: usize| out.push_str(&"  ".repeat(depth));
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Number(text) => out.push_str(text),
            Json::String(text) => out.push_str(&serde_json::to_string(text).unwrap_or_default()),
            Json::Array(items) if items.is_empty() => out.push_str("[]"),
            Json::Object(fields) if fields.is_empty() => out.push_str("{}"),
            Json::Array(items) => {
                out.push_str("[\n");
                for (i, item) in items.iter().enumerate() {
                    pad(out, depth + 1);
                    item.write_pretty(out, depth + 1);
                    out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
                }
                pad(out, depth);
                out.push(']');
            }
            Json::Object(fields) => {
                out.push_str("{\n");
                for (i, (key, value)) in fields.iter().enumerate() {
                    pad(out, depth + 1);
                    out.push_str(&serde_json::to_string(key).unwrap_or_default());
                    out.push_str(": ");
                    value.write_pretty(out, depth + 1);
                    out.push_str(if i + 1 < fields.len() { ",\n" } else { "\n" });
                }
                pad(out, depth);
                out.push('}');
            }
        }
    }

    /// Parses one value at the start of `bytes`; returns it with the offset after it.
    pub(super) fn parse(
        bytes: &[u8],
        max_depth: usize,
    ) -> std::result::Result<(Self, usize), String> {
        let mut parser = Parser {
            bytes,
            at: 0,
            depth: 0,
            max_depth,
        };
        let value = parser.value()?;
        parser.whitespace();
        Ok((value, parser.at))
    }

    pub(super) fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub(super) fn array(&self) -> Result<&[Json]> {
        match self {
            Json::Array(values) => Ok(values),
            _ => Err(invalid("expected a JSON array")),
        }
    }

    /// The typed attribute value of the structured importer.
    pub(super) fn attribute(&self) -> Value {
        match self {
            Json::Null => Value::Null,
            Json::Bool(b) => json!(b),
            Json::Number(text) => match integer(text) {
                Some(n) => json!(n),
                None => float_value(text.parse().unwrap_or(f64::NAN)),
            },
            Json::String(text) => json!(text),
            Json::Array(values) => {
                Value::Array(values.iter().take(4096).map(Json::attribute).collect())
            }
            Json::Object(fields) => json!({"$map": fields.iter().take(4096)
                .map(|(k, v)| pair(k, v.attribute())).collect::<Vec<_>>()}),
        }
    }
}

pub(super) struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
    depth: usize,
    max_depth: usize,
}

impl Parser<'_> {
    pub(super) fn whitespace(&mut self) {
        while self.at < self.bytes.len()
            && matches!(self.bytes[self.at], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.at += 1;
        }
    }

    pub(super) fn error<T>(&self, what: &str) -> std::result::Result<T, String> {
        Err(format!("{what} at byte {}", self.at))
    }

    pub(super) fn value(&mut self) -> std::result::Result<Json, String> {
        self.whitespace();
        match self.bytes.get(self.at) {
            Some(b'{') => self.container(true),
            Some(b'[') => self.container(false),
            Some(b'"') => self.string().map(Json::String),
            Some(b't') => self.literal("true", Json::Bool(true)),
            Some(b'f') => self.literal("false", Json::Bool(false)),
            Some(b'n') => self.literal("null", Json::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(_) => self.error("unexpected character"),
            None => self.error("unexpected end of JSON"),
        }
    }

    pub(super) fn literal(&mut self, word: &str, value: Json) -> std::result::Result<Json, String> {
        if self.bytes[self.at..].starts_with(word.as_bytes()) {
            self.at += word.len();
            Ok(value)
        } else {
            self.error("invalid literal")
        }
    }

    pub(super) fn container(&mut self, object: bool) -> std::result::Result<Json, String> {
        self.depth += 1;
        if self.depth > self.max_depth {
            return self.error("JSON nesting too deep");
        }
        self.at += 1;
        let close = if object { b'}' } else { b']' };
        let mut fields = Vec::new();
        let mut values = Vec::new();
        self.whitespace();
        if self.bytes.get(self.at) == Some(&close) {
            self.at += 1;
        } else {
            loop {
                if object {
                    self.whitespace();
                    if self.bytes.get(self.at) != Some(&b'"') {
                        return self.error("expected a property name");
                    }
                    let key = self.string()?;
                    self.whitespace();
                    if self.bytes.get(self.at) != Some(&b':') {
                        return self.error("expected ':'");
                    }
                    self.at += 1;
                    fields.push((key, self.value()?));
                } else {
                    values.push(self.value()?);
                }
                self.whitespace();
                match self.bytes.get(self.at) {
                    Some(b',') => self.at += 1,
                    Some(&c) if c == close => {
                        self.at += 1;
                        break;
                    }
                    _ => return self.error("expected ',' or the end of the container"),
                }
            }
        }
        self.depth -= 1;
        Ok(if object {
            Json::Object(fields)
        } else {
            Json::Array(values)
        })
    }

    pub(super) fn hex4(&mut self) -> std::result::Result<u32, String> {
        let digits = self
            .bytes
            .get(self.at..self.at + 4)
            .and_then(|d| std::str::from_utf8(d).ok())
            .and_then(|d| u32::from_str_radix(d, 16).ok());
        match digits {
            Some(n) => {
                self.at += 4;
                Ok(n)
            }
            None => self.error("invalid \\u escape"),
        }
    }

    pub(super) fn string(&mut self) -> std::result::Result<String, String> {
        self.at += 1;
        let mut out = Vec::new();
        loop {
            let Some(&b) = self.bytes.get(self.at) else {
                return self.error("unterminated string");
            };
            self.at += 1;
            match b {
                b'"' => break,
                b'\\' => {
                    let Some(&escape) = self.bytes.get(self.at) else {
                        return self.error("unterminated escape");
                    };
                    self.at += 1;
                    let c = match escape {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let unit = self.hex4()?;
                            if (0xD800..0xDC00).contains(&unit)
                                && self.bytes.get(self.at..self.at + 2) == Some(b"\\u")
                            {
                                let save = self.at;
                                self.at += 2;
                                let low = self.hex4()?;
                                if (0xDC00..0xE000).contains(&low) {
                                    char::from_u32(
                                        0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00),
                                    )
                                    .unwrap_or('\u{FFFD}')
                                } else {
                                    self.at = save;
                                    '\u{FFFD}'
                                }
                            } else {
                                char::from_u32(unit).unwrap_or('\u{FFFD}')
                            }
                        }
                        _ => return self.error("invalid escape"),
                    };
                    let mut buffer = [0; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
                }
                0..0x20 => return self.error("control character in string"),
                _ => out.push(b),
            }
        }
        String::from_utf8(out).or_else(|_| self.error("invalid UTF-8 in string"))
    }

    pub(super) fn number(&mut self) -> std::result::Result<Json, String> {
        let start = self.at;
        let bytes = self.bytes;
        let digits = |at: &mut usize| {
            let begin = *at;
            while *at < bytes.len() && bytes[*at].is_ascii_digit() {
                *at += 1;
            }
            *at - begin
        };
        let mut at = self.at;
        if bytes.get(at) == Some(&b'-') {
            at += 1;
        }
        let whole = digits(&mut at);
        if whole == 0 || (whole > 1 && bytes[at - whole] == b'0') {
            return self.error("invalid number");
        }
        if bytes.get(at) == Some(&b'.') {
            at += 1;
            if digits(&mut at) == 0 {
                return self.error("invalid number");
            }
        }
        if matches!(bytes.get(at), Some(b'e' | b'E')) {
            at += 1;
            if matches!(bytes.get(at), Some(b'+' | b'-')) {
                at += 1;
            }
            if digits(&mut at) == 0 {
                return self.error("invalid number");
            }
        }
        self.at = at;
        Ok(Json::Number(
            String::from_utf8_lossy(&bytes[start..at]).into_owned(),
        ))
    }
}
