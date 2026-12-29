//! A direct encoder for the `record` lines of canonical JSONL, the ones an SDK sends by the thousand (CORE-06).
//!
//! It takes a strict subset of what [`super::exchange`] accepts and gives up (`None`) on everything else: a line it
//! cannot take, valid or not, goes through `serde_json::Value`, which stays the only authority on what is accepted and
//! on every error. For the lines it takes, the bytes are the same (`encodes_like_the_general_path`, and the `jsonl`
//! fuzz target compares both).
use super::{
    exchange::{encode_value, hex_bytes, timestamp_text},
    wire::{signed, string, var},
};
use serde_json::Value;
use std::{borrow::Cow, collections::HashMap};

/// A value of a record's member.
enum Item<'a> {
    Null,
    Bool(bool),
    /// An integer, or a decimal without an exponent, as written.
    Number(&'a str),
    Text(Cow<'a, str>),
    /// An array or object.
    Nested(Value),
}

impl<'a> Item<'a> {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    fn number(&self, max: u64) -> Option<u64> {
        match self {
            Self::Number(text) => text.parse().ok().filter(|&n| n <= max),
            _ => None,
        }
    }

    fn encode(&self, out: &mut Vec<u8>) -> Option<()> {
        match self {
            Self::Null => out.push(0),
            Self::Bool(value) => out.push(1 + u8::from(*value)),
            Self::Number(text) => {
                if let Ok(n) = text.parse::<i64>() {
                    out.push(3);
                    signed(out, n);
                } else if let Ok(n) = text.parse::<u64>() {
                    out.push(4);
                    var(out, n);
                } else {
                    out.push(5);
                    out.extend(text.parse::<f64>().ok()?.to_bits().to_le_bytes());
                }
            }
            Self::Text(text) => {
                out.push(6);
                string(out, text);
            }
            Self::Nested(value) => encode_value(value, out, 0).ok()?,
        }
        Some(())
    }
}

/// An explicit null is an absent member, except for the body.
fn given(item: Option<Item<'_>>) -> Option<Item<'_>> {
    item.filter(|item| !matches!(item, Item::Null))
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Reader<'a> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.at += 1;
        }
    }

    /// The next byte after white space is `wanted`: takes it.
    fn take(&mut self, wanted: u8) -> bool {
        self.space();
        let found = self.peek() == Some(wanted);
        self.at += usize::from(found);
        found
    }

    fn string(&mut self) -> Option<Cow<'a, str>> {
        if !self.take(b'"') {
            return None;
        }
        let start = self.at;
        let bytes = self.text.as_bytes();
        let mut escaped = false;
        loop {
            match *bytes.get(self.at)? {
                b'"' => break,
                b'\\' => {
                    escaped = true;
                    self.at += 2;
                }
                0..0x20 => return None,
                _ => self.at += 1,
            }
        }
        self.at += 1;
        if escaped {
            serde_json::from_str(self.text.get(start - 1..self.at)?)
                .ok()
                .map(Cow::Owned)
        } else {
            self.text.get(start..self.at - 1).map(Cow::Borrowed)
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        self.at - start
    }

    fn number(&mut self) -> Option<&'a str> {
        let start = self.at;
        self.at += usize::from(self.peek() == Some(b'-'));
        let zero = self.peek() == Some(b'0');
        let whole = self.digits();
        if whole == 0 || zero && whole > 1 {
            return None;
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            if self.digits() == 0 {
                return None;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            return None;
        }
        self.text.get(start..self.at)
    }

    fn word(&mut self, word: &str, item: Item<'a>) -> Option<Item<'a>> {
        self.text.get(self.at..)?.starts_with(word).then(|| {
            self.at += word.len();
            item
        })
    }

    fn item(&mut self) -> Option<Item<'a>> {
        self.space();
        match self.peek()? {
            b'"' => self.string().map(Item::Text),
            b'-' | b'0'..=b'9' => self.number().map(Item::Number),
            b'n' => self.word("null", Item::Null),
            b't' => self.word("true", Item::Bool(true)),
            b'f' => self.word("false", Item::Bool(false)),
            b'[' | b'{' => {
                let mut values =
                    serde_json::Deserializer::from_str(self.text.get(self.at..)?).into_iter();
                let value = values.next()?.ok()?;
                self.at += values.byte_offset();
                Some(Item::Nested(value))
            }
            _ => None,
        }
    }

    /// `[[name, value], …]`, encoded without its count.
    fn attributes(&mut self, out: &mut Vec<u8>) -> Option<u64> {
        if !self.take(b'[') {
            return None;
        }
        let mut count = 0;
        if self.take(b']') {
            return Some(count);
        }
        loop {
            if !self.take(b'[') {
                return None;
            }
            string(out, &self.string()?);
            if !self.take(b',') {
                return None;
            }
            self.item()?.encode(out)?;
            if !self.take(b']') {
                return None;
            }
            count += 1;
            if count > 4096 {
                return None;
            }
            if !self.take(b',') {
                return self.take(b']').then_some(count);
            }
        }
    }
}

/// The members a record may have. The order of the first ones is the order of the encoded fields.
const MEMBERS: [&str; 18] = [
    "observed_time",
    "monotonic_ns",
    "schema",
    "event_id",
    "event",
    "body",
    "trace_id",
    "span_id",
    "trace_flags",
    "operation_id",
    "parent_operation_id",
    "correlation_id",
    "context",
    "flags",
    "type",
    "seq",
    "time",
    "severity_number",
];

/// Buffers kept from line to line.
#[derive(Default)]
pub struct Scratch {
    fields: Vec<u8>,
    attributes: Vec<u8>,
}

/// Appends the record of `line` to `out`, or leaves `out` as it was and returns `None`.
pub fn record(
    line: &str,
    schemas: &HashMap<i32, u64>,
    contexts: &HashMap<i32, u64>,
    expected: u64,
    scratch: &mut Scratch,
    out: &mut Vec<u8>,
) -> Option<()> {
    let mut reader = Reader { text: line, at: 0 };
    let mut members: [Option<Item<'_>>; MEMBERS.len()] = [const { None }; MEMBERS.len()];
    let mut attributes = None;
    scratch.attributes.clear();
    if !reader.take(b'{') {
        return None;
    }
    loop {
        let name = reader.string()?;
        if !reader.take(b':') {
            return None;
        }
        if name == "attributes" {
            // A repeated member: the last one counts, which the general path knows.
            if attributes.is_some() {
                return None;
            }
            attributes = Some(reader.attributes(&mut scratch.attributes)?);
        } else {
            // Exceptions and unknown members take the general path.
            let slot = &mut members[MEMBERS.iter().position(|member| *member == name)?];
            if slot.is_some() {
                return None;
            }
            *slot = Some(reader.item()?);
        }
        if !reader.take(b',') {
            break;
        }
    }
    if !reader.take(b'}') {
        return None;
    }
    reader.space();
    if reader.at != line.len() {
        return None;
    }

    let [
        observed,
        monotonic,
        schema,
        event_id,
        event,
        body,
        trace,
        span,
        trace_flags,
        operation,
        parent,
        correlation,
        context,
        flags,
        kind,
        sequence,
        time,
        severity,
    ] = members;
    if kind?.text()? != "record" || sequence?.text()?.parse::<u64>().ok()? != expected {
        return None;
    }
    let reference = |item: Option<Item<'_>>, table: &HashMap<i32, u64>| match given(item) {
        Some(item) => {
            let id = item.number(i32::MAX as u64)?;
            table.get(&(id as i32)).copied()
        }
        None => Some(0),
    };
    let fields = &mut scratch.fields;
    fields.clear();
    let mut presence = 0u64;
    if let Some(item) = given(observed) {
        presence |= 1;
        signed(fields, timestamp_text(item.text()?).ok()?);
    }
    if let Some(item) = given(monotonic) {
        presence |= 1 << 1;
        signed(fields, item.text()?.parse().ok()?);
    }
    let schema = reference(schema, schemas)?;
    if schema != 0 {
        presence |= 1 << 2;
        var(fields, schema);
    }
    if let Some(item) = given(event_id) {
        let id = item.number(u64::from(u32::MAX))?;
        if id != 0 {
            presence |= 1 << 3;
            var(fields, id);
        }
    }
    if let Some(item) = given(event) {
        presence |= 1 << 4;
        string(fields, item.text()?);
    }
    if let Some(item) = body {
        presence |= 1 << 5;
        item.encode(fields)?;
    }
    if let Some(item) = given(trace) {
        let id = hex_bytes::<16>(item.text()?).ok()?;
        if id != [0; 16] {
            presence |= 1 << 6;
            fields.extend(id);
        }
    }
    if let Some(item) = given(span) {
        let id = hex_bytes::<8>(item.text()?).ok()?;
        if id != [0; 8] {
            presence |= 1 << 7;
            fields.extend(id.into_iter().rev());
        }
    }
    if let Some(item) = given(trace_flags) {
        presence |= 1 << 8;
        fields.push(item.number(255)? as u8);
    }
    for (i, item) in [operation, parent, correlation].into_iter().enumerate() {
        if let Some(item) = given(item) {
            presence |= 1 << (9 + i);
            string(fields, item.text()?);
        }
    }
    let context = reference(context, contexts)?;
    if context != 0 {
        presence |= 1 << 13;
        var(fields, context);
    }
    if let Some(item) = given(flags) {
        presence |= 1 << 14;
        fields.push(item.number(7)? as u8);
    }
    let time = timestamp_text(time?.text()?).ok()?;
    let severity = severity?.number(24)? as u8;
    // Nothing fails from here on.
    var(out, presence);
    var(out, expected);
    signed(out, time);
    out.push(severity);
    out.extend_from_slice(fields);
    var(out, attributes.unwrap_or(0));
    out.extend_from_slice(&scratch.attributes);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::super::exchange::normalize_with;
    use super::*;

    const HEAD: &str = concat!(
        "{\"type\":\"header\",\"format\":\"latticelog.jsonl\",\"version\":1}\n",
        "{\"type\":\"schema\",\"ref\":1,\"id\":7,\"name\":\"order.placed\",\"version\":1,\"severity_number\":9,",
        "\"fields\":[{\"name\":\"order\",\"kind\":\"Int64\"}]}\n",
        "{\"type\":\"context\",\"ref\":3,\"kind\":\"Resource\",\"attributes\":[[\"service.name\",\"checkout\"]]}\n",
    );
    const START: &str =
        r#""type":"record","seq":"5","time":"2026-01-01T00:00:00Z","severity_number":9"#;

    /// The outcome of the general path, after checking that the other one has the same bytes or the same error.
    fn both(record: &str) -> Result<Vec<u8>, String> {
        let document = format!("{HEAD}{record}\n");
        let [direct, general] = [true, false].map(|direct| {
            normalize_with(document.as_bytes(), &"07".repeat(16), 5, 1, direct)
                .map_err(|error| error.to_string())
        });
        assert_eq!(direct, general, "{record}");
        general
    }

    fn takes(line: &str) -> bool {
        let (schemas, contexts) = (HashMap::from([(1, 1)]), HashMap::from([(3, 1)]));
        let mut out = vec![1, 2];
        let taken = record(
            line,
            &schemas,
            &contexts,
            5,
            &mut Scratch::default(),
            &mut out,
        );
        assert!(taken.is_some() || out == [1, 2], "{line}");
        taken.is_some()
    }

    #[test]
    fn encodes_like_the_general_path() {
        // Extra members of a valid record, and whether the direct encoder takes them.
        let members = [
            ("", true),
            (
                r#","body":"order processed","attributes":[["n",0],["id",41],["amount",19.99],["region","us-east"]]"#,
                true,
            ),
            (
                r#","body":null,"event":null,"context":null,"schema":null,"flags":null,"trace_id":null"#,
                true,
            ),
            (
                r#","context":3,"schema":1,"event_id":12,"event":"order.placed","flags":5,"monotonic_ns":"-77""#,
                true,
            ),
            (
                r#","observed_time":"2026-01-01T00:00:01.5Z","trace_id":"0123456789abcdef0123456789ABCDEF","span_id":"0123456789abcdef","trace_flags":1"#,
                true,
            ),
            (
                r#","trace_id":"00000000000000000000000000000000","span_id":"0000000000000000","event_id":0"#,
                true,
            ),
            (
                r#","operation_id":"op","parent_operation_id":"","correlation_id":"c-1""#,
                true,
            ),
            (
                r#","body":"tab\t quote\" slash\\ \u00e9 \ud83d\ude00 ñ","attributes":[["k\"ey","línea\n"]]"#,
                true,
            ),
            (
                r#","attributes":[["a",9223372036854775807],["b",-9223372036854775808],["c",18446744073709551615],["d",18446744073709551616],["e",-0],["f",-0.0],["g",0.1],["h",123456789012345678901234567890.5]]"#,
                true,
            ),
            (
                r#","attributes":[["a",true],["b",false],["c",null],["d",[1,"x",[null]]],["e",{"z":1,"a":2}],["f",{"$u64":"9"}],["g",{"$uuid":"0123456789abcdef0123456789abcdef"}],["h",{"$map":[["z",1],["a",1.5]]}]]"#,
                true,
            ),
            (" , \"attributes\" : [ ] ", true),
            (r#","attributes":null"#, false),
            (
                r#","attributes":[["a",1e5],["b",1E-3],["c",-2.5e+2]]"#,
                false,
            ),
            (
                r#","exception":{"type":"E","message":"m","stack":"s"}"#,
                false,
            ),
            (r#","unknown":[1,2]"#, false),
            (r#","body":"one","body":"two""#, false),
            (r#","attributes":[["a",1]],"attributes":[["b",2]]"#, false),
            (r#","event":7"#, false),
        ];
        for (extra, direct) in members {
            let line = format!("{{{START}{extra}}}");
            assert!(both(&line).is_ok(), "{line}");
            assert_eq!(takes(&line), direct, "{line}");
            // Damage: every prefix, and every byte replaced by ones that mean something to a JSON reader.
            for at in (0..line.len()).filter(|&at| line.is_char_boundary(at)) {
                let _ = both(&line[..at]);
                let width = line[at..].chars().next().unwrap().len_utf8();
                for new in [
                    "", "\"", "\\", "0", "-", ".", ",", "]", "}", "\t", "\u{1}", "ñ",
                ] {
                    let _ = both(&format!("{}{new}{}", &line[..at], &line[at + width..]));
                }
            }
        }
    }

    #[test]
    fn invalid_records_fail_the_same_way() {
        for extra in [
            r#","context":4"#,
            r#","schema":-1"#,
            r#","flags":8"#,
            r#","trace_flags":256"#,
            r#","trace_id":"01""#,
            r#","monotonic_ns":5"#,
            r#","event_id":4294967296"#,
            r#","attributes":[["a"]]"#,
            r#","attributes":[["a",1,2]]"#,
            r#","attributes":[[1,1]]"#,
            r#","attributes":[["a",01]]"#,
            r#","attributes":[["a",1.]]"#,
            r#","attributes":[["a",{"$ts":"x"}]]"#,
            r#","observed_time":"yesterday""#,
            r#","body":"\ud800""#,
        ] {
            assert!(both(&format!("{{{START}{extra}}}")).is_err(), "{extra}");
        }
        for line in [
            START.replace("\"5\"", "\"6\""),
            START.replace("\"5\"", "5"),
            START.replace(":9", ":25"),
        ] {
            assert!(both(&format!("{{{line}}}")).is_err(), "{line}");
        }
        let many = |count| {
            let pairs = vec![r#"["a",1]"#; count].join(",");
            both(&format!("{{{START},\"attributes\":[{pairs}]}}")).is_ok()
        };
        assert!(many(4096) && !many(4097));
    }

    #[test]
    fn times_match_the_full_parser() {
        let full = |text: &str| {
            chrono::DateTime::parse_from_rfc3339(text)
                .ok()
                .and_then(|time| time.timestamp_nanos_opt())
        };
        let check = |text: &str| assert_eq!(timestamp_text(text).ok(), full(text), "{text}");
        for year in (1690..2210).chain([1600, 1677, 1678, 2262, 2263, 9999]) {
            for day in [
                "01-01", "02-28", "02-29", "03-01", "04-31", "12-31", "13-01", "00-10", "06-00",
            ] {
                check(&format!("{year}-{day}T23:59:59.000000001Z"));
            }
        }
        for text in [
            "2026-01-01T00:00:00.Z",
            "2026-01-01T00:00:00.5Z",
            "2026-01-01T00:00:00.123456789Z",
            "2026-01-01T00:00:00.1234567891Z",
            "2026-01-01T24:00:00Z",
            "2026-01-01T00:60:00Z",
            "2026-06-30T23:59:60Z",
            "2026-01-01t00:00:00z",
            "2026-01-01 00:00:00Z",
            "2026-01-01T00:00:00+02:00",
            "2026-01-01T00:00:00",
            "2026-01-01T0a:00:00Z",
            "2026-01-01T00:00:00.-1Z",
            "",
            "Z",
        ] {
            check(text);
        }
    }
}
