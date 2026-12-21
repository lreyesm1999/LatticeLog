use super::{
    store::{
        self, Entry,
        sidecar::{self, Key, Probe, Side},
    },
    wire::{Block, Contexts, Row, Schemas, WireValue},
};
use crate::{Result, records::Bytes};
use chrono::DateTime;
use std::{borrow::Cow, cmp::Ordering};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Op {
    fn test(self, order: Ordering) -> bool {
        match self {
            Self::Eq => order.is_eq(),
            Self::Ne => !order.is_eq(),
            Self::Lt => order.is_lt(),
            Self::Le => !order.is_gt(),
            Self::Gt => order.is_gt(),
            Self::Ge => !order.is_lt(),
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Field<'a> {
    Time,
    Level,
    Event,
    EventId,
    Service,
    Sequence,
    Body,
    Text,
    Trace,
    Span,
    Operation,
    ParentOperation,
    Correlation,
    ExceptionType,
    ExceptionMessage,
    Attr(&'a str),
    Context(&'a str),
}

impl<'a> Field<'a> {
    fn parse(name: &'a str, quoted: bool) -> std::result::Result<Self, String> {
        if quoted {
            return Ok(Self::Attr(name));
        }
        let lower = name.to_ascii_lowercase();
        Ok(match lower.as_str() {
            "time" | "timestamp" | "@t" => Self::Time,
            "level" | "severity" | "@l" => Self::Level,
            "event" | "event_name" | "name" => Self::Event,
            "event_id" => Self::EventId,
            "service" | "service.name" => Self::Service,
            "seq" | "sequence" => Self::Sequence,
            "body" | "message" | "@m" => Self::Body,
            "trace_id" | "traceid" => Self::Trace,
            "span_id" | "spanid" => Self::Span,
            "operation_id" => Self::Operation,
            "parent_operation_id" => Self::ParentOperation,
            "correlation_id" => Self::Correlation,
            "exception.type" => Self::ExceptionType,
            "exception.message" => Self::ExceptionMessage,
            "text" => Self::Text,
            s if s.starts_with("ctx.") && name.len() > 4 => Self::Context(&name[4..]),
            s if s.starts_with("attr.") && name.len() > 5 => Self::Attr(&name[5..]),
            s if s.starts_with("attributes.") && name.len() > 11 => Self::Attr(&name[11..]),
            _ if name.encode_utf16().count() <= 256 => Self::Attr(name),
            _ => return Err("invalid field name".into()),
        })
    }
}

#[derive(Debug)]
enum Literal<'a> {
    Null,
    Bool(bool),
    Text(Cow<'a, str>),
    Int(i64, &'a str),
    Uint(u64, &'a str),
    Float(f64, &'a str),
}

impl Literal<'_> {
    fn text(&self) -> &str {
        match self {
            Self::Null => "null",
            Self::Bool(true) => "true",
            Self::Bool(false) => "false",
            Self::Text(s) => s,
            Self::Int(_, s) | Self::Uint(_, s) | Self::Float(_, s) => s,
        }
    }

    fn substring(&self) -> Cow<'_, str> {
        match self {
            Self::Null => "".into(),
            Self::Bool(true) => "True".into(),
            Self::Bool(false) => "False".into(),
            Self::Int(n, _) => n.to_string().into(),
            Self::Uint(n, _) => n.to_string().into(),
            Self::Float(n, _) => n.to_string().into(),
            Self::Text(s) => Cow::Borrowed(s),
        }
    }

    fn time(&self) -> Option<i64> {
        match self {
            Self::Int(n, _) => Some(*n),
            _ => DateTime::parse_from_rfc3339(self.text())
                .ok()?
                .timestamp_nanos_opt(),
        }
    }

    fn level(&self) -> Option<u8> {
        let s = self.text().trim();
        if let Self::Int(n, _) = self {
            return u8::try_from(*n).ok().filter(|&n| n <= 24);
        }
        if let Ok(n) = s.parse::<u8>() {
            return (n <= 24).then_some(n);
        }
        let (word, tier) = match s.as_bytes().last() {
            Some(&b) if b.is_ascii_digit() => (&s[..s.len() - 1], b - b'0'),
            _ => (s, 1),
        };
        if !(1..=4).contains(&tier) {
            return None;
        }
        if word.eq_ignore_ascii_case("UNSPECIFIED") && tier == 1 {
            return Some(0);
        }
        ["TRACE", "DEBUG", "INFO", "WARN", "ERROR", "FATAL"]
            .iter()
            .position(|name| word.eq_ignore_ascii_case(name))
            .map(|base| base as u8 * 4 + tier)
    }

    fn float(&self) -> Option<f64> {
        match self {
            Self::Float(n, _) => Some(*n),
            Self::Int(n, _) => Some(*n as f64),
            Self::Uint(n, _) => Some(*n as f64),
            _ => None,
        }
    }
}

#[derive(Debug)]
enum Expr<'a> {
    True,
    And(Vec<Self>),
    Or(Vec<Self>),
    Not(Box<Self>),
    Exists(Field<'a>),
    Compare(Field<'a>, Op, Literal<'a>),
    In(Field<'a>, Vec<Literal<'a>>),
    Match(Field<'a>, bool, Literal<'a>),
}

#[derive(Debug)]
enum Token<'a> {
    Word(&'a str, bool),
    String(Cow<'a, str>),
    Number(Literal<'a>),
    Op(Op),
    Open,
    Close,
    Comma,
    Tilde,
}
type ParseResult<T> = std::result::Result<T, String>;

fn lex(input: &str) -> ParseResult<Vec<Token<'_>>> {
    let mut tokens = Vec::new();
    let mut scan = input.char_indices().peekable();
    while let Some((start, ch)) = scan.next() {
        let token = match ch {
            c if c.is_whitespace() => continue,
            '(' => Token::Open,
            ')' => Token::Close,
            ',' => Token::Comma,
            '~' => Token::Tilde,
            '\'' | '"' | '\u{60}' => {
                let mut from = start + 1;
                let mut joined = String::new();
                loop {
                    let Some((end, c)) = scan.next() else {
                        return Err(format!("unterminated quoted value at {start}"));
                    };
                    if c != ch {
                        continue;
                    }
                    if ch == '\u{60}' {
                        break Token::Word(&input[from..end], true);
                    }
                    if scan.peek().is_some_and(|&(_, c)| c == ch) {
                        joined.push_str(&input[from..end]);
                        joined.push(ch);
                        from = scan.next().unwrap().0 + 1;
                    } else if joined.is_empty() {
                        break Token::String(Cow::Borrowed(&input[from..end]));
                    } else {
                        joined.push_str(&input[from..end]);
                        break Token::String(Cow::Owned(joined));
                    }
                }
            }
            '=' | '!' | '<' | '>' => {
                let follow = scan.peek().map(|&(_, c)| c);
                let (op, two) = match (ch, follow) {
                    ('=', Some('=')) => (Op::Eq, true),
                    ('!', Some('=')) | ('<', Some('>')) => (Op::Ne, true),
                    ('<', Some('=')) => (Op::Le, true),
                    ('>', Some('=')) => (Op::Ge, true),
                    ('=', _) => (Op::Eq, false),
                    ('<', _) => (Op::Lt, false),
                    ('>', _) => (Op::Gt, false),
                    _ => return Err(format!("unexpected operator at {start}")),
                };
                if two {
                    scan.next();
                }
                Token::Op(op)
            }
            c if c.is_ascii_digit()
                || c == '-' && scan.peek().is_some_and(|&(_, c)| c.is_ascii_digit()) =>
            {
                let mut previous = c;
                while let Some(&(_, c)) = scan.peek() {
                    if !(c.is_ascii_alphanumeric()
                        || matches!(c, '.' | '_')
                        || matches!(c, '+' | '-') && matches!(previous, 'e' | 'E'))
                    {
                        break;
                    }
                    previous = c;
                    scan.next();
                }
                let s = &input[start..scan.peek().map_or(input.len(), |&(i, _)| i)];
                let num = if s.contains('_') {
                    Cow::Owned(s.replace('_', ""))
                } else {
                    Cow::Borrowed(s)
                };
                if let Ok(n) = num.parse() {
                    Token::Number(Literal::Int(n, s))
                } else if let Ok(n) = num.parse() {
                    Token::Number(Literal::Uint(n, s))
                } else if let Ok(n) = num.parse() {
                    Token::Number(Literal::Float(n, s))
                } else {
                    Token::Word(s, false)
                }
            }
            c if c.is_alphabetic() || matches!(c, '_' | '@') => {
                while scan.peek().is_some_and(|&(_, c)| {
                    c.is_alphanumeric() || matches!(c, '_' | '.' | '-' | '@' | '/' | ':')
                }) {
                    scan.next();
                }
                Token::Word(
                    &input[start..scan.peek().map_or(input.len(), |&(i, _)| i)],
                    false,
                )
            }
            _ => return Err(format!("unexpected character at {start}")),
        };
        tokens.push(token);
    }
    Ok(tokens)
}

struct Parser<'a> {
    tokens: std::iter::Peekable<std::vec::IntoIter<Token<'a>>>,
}

impl<'a> Parser<'a> {
    fn keyword(&mut self, key: &str) -> bool {
        if matches!(self.tokens.peek(), Some(Token::Word(w, false)) if w.eq_ignore_ascii_case(key))
        {
            self.tokens.next();
            true
        } else {
            false
        }
    }

    fn take(&mut self, token: Token<'_>) -> bool {
        if self
            .tokens
            .peek()
            .is_some_and(|next| std::mem::discriminant(next) == std::mem::discriminant(&token))
        {
            self.tokens.next();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, token: Token<'_>, name: &str) -> ParseResult<()> {
        self.take(token)
            .then_some(())
            .ok_or_else(|| format!("expected {name}"))
    }

    fn or(&mut self, depth: u8) -> ParseResult<Expr<'a>> {
        let first = self.and(depth)?;
        if !self.keyword("OR") {
            return Ok(first);
        }
        let mut parts = vec![first];
        loop {
            parts.push(self.and(depth)?);
            if !self.keyword("OR") {
                return Ok(Expr::Or(parts));
            }
        }
    }

    fn and(&mut self, depth: u8) -> ParseResult<Expr<'a>> {
        let first = self.unary(depth)?;
        if !self.keyword("AND") {
            return Ok(first);
        }
        let mut parts = vec![first];
        loop {
            parts.push(self.unary(depth)?);
            if !self.keyword("AND") {
                return Ok(Expr::And(parts));
            }
        }
    }

    fn unary(&mut self, depth: u8) -> ParseResult<Expr<'a>> {
        if depth > 64 {
            return Err("query nesting too deep".into());
        }
        if self.keyword("NOT") {
            return Ok(Expr::Not(Box::new(self.unary(depth + 1)?)));
        }
        if self.take(Token::Open) {
            let expr = self.or(depth + 1)?;
            self.expect(Token::Close, ")")?;
            return Ok(expr);
        }
        if self.keyword("EXISTS") {
            self.expect(Token::Open, "(")?;
            let field = self.field()?;
            self.expect(Token::Close, ")")?;
            return Ok(Expr::Exists(field));
        }
        if self.keyword("TRUE") {
            return Ok(Expr::True);
        }
        let field = self.field()?;
        if let Some(Token::Op(op)) = self.tokens.peek() {
            let op = *op;
            self.tokens.next();
            let value = self.literal()?;
            check_literal(&field, &value)?;
            Ok(Expr::Compare(field, op, value))
        } else if self.keyword("IN") {
            self.expect(Token::Open, "(")?;
            let mut values = Vec::new();
            loop {
                let value = self.literal()?;
                check_literal(&field, &value)?;
                values.push(value);
                if values.len() > 1024 {
                    return Err("IN list longer than 1024".into());
                }
                if !self.take(Token::Comma) {
                    break;
                }
            }
            self.expect(Token::Close, ")")?;
            Ok(Expr::In(field, values))
        } else if self.keyword("STARTSWITH") {
            Ok(Expr::Match(field, true, self.literal()?))
        } else if self.keyword("CONTAINS") || self.take(Token::Tilde) {
            Ok(Expr::Match(field, false, self.literal()?))
        } else if self.keyword("IS") {
            let present = self.keyword("NOT");
            if !self.keyword("NULL") {
                return Err("expected NULL after IS".into());
            }
            let exists = Expr::Exists(field);
            Ok(if present {
                exists
            } else {
                Expr::Not(Box::new(exists))
            })
        } else {
            Err("expected a comparison operator".into())
        }
    }

    fn field(&mut self) -> ParseResult<Field<'a>> {
        match self.tokens.next() {
            Some(Token::Word(name, quoted)) => Field::parse(name, quoted),
            _ => Err("expected a field name".into()),
        }
    }

    fn literal(&mut self) -> ParseResult<Literal<'a>> {
        Ok(match self.tokens.next() {
            Some(Token::Number(value)) => value,
            Some(Token::String(value)) => Literal::Text(value),
            Some(Token::Word(word, false)) if word.eq_ignore_ascii_case("NULL") => Literal::Null,
            Some(Token::Word(word, false)) if word.eq_ignore_ascii_case("TRUE") => {
                Literal::Bool(true)
            }
            Some(Token::Word(word, false)) if word.eq_ignore_ascii_case("FALSE") => {
                Literal::Bool(false)
            }
            Some(Token::Word(word, _)) => Literal::Text(Cow::Borrowed(word)),
            _ => return Err("expected a comparison value".into()),
        })
    }
}

fn check_literal(field: &Field<'_>, value: &Literal<'_>) -> ParseResult<()> {
    if matches!(value, Literal::Null) {
        return Ok(());
    }
    match field {
        Field::Level if value.level().is_none() => {
            Err(format!("invalid severity '{}'", value.text()))
        }
        Field::Time if value.time().is_none() => {
            Err(format!("invalid timestamp '{}'", value.text()))
        }
        _ => Ok(()),
    }
}

pub struct Predicate<'a>(Expr<'a>);

impl<'a> Predicate<'a> {
    pub fn unfiltered(&self) -> bool {
        matches!(self.0, Expr::True)
    }

    pub fn parse(input: &'a str) -> ParseResult<Self> {
        if input.len() > 8192 && input.encode_utf16().count() > 8192 {
            return Err("query longer than 8192 characters".into());
        }
        let mut parser = Parser {
            tokens: lex(input)?.into_iter().peekable(),
        };
        if parser.tokens.peek().is_none() {
            return Ok(Self(Expr::True));
        }
        let expr = parser.or(1)?;
        if parser.tokens.peek().is_some() {
            return Err("unexpected trailing query input".into());
        }
        Ok(Self(expr))
    }

    /// Why no record of the block can match, or `None` when some may.
    pub fn rules_out(
        &self,
        entry: &Entry,
        summaries: bool,
        index: Option<&Probe<'_>>,
    ) -> Option<&'static str> {
        self.0.rules_out(&BlockView {
            entry,
            summaries,
            index,
        })
    }

    /// Whether the segment's id filter rules out every record.
    pub fn rules_out_segment(&self, bloom: &crate::index::Bloom) -> bool {
        self.0.rules_out_segment(bloom)
    }

    /// Whether a block index could rule out blocks that the footer cannot.
    pub fn uses_block_index(&self) -> bool {
        self.0.uses_block_index()
    }

    /// Each condition and the index that can serve it, for `--explain`.
    pub fn explain(&self) -> Vec<(String, &'static str)> {
        let mut out = Vec::new();
        self.0.explain(false, &mut out);
        out
    }

    pub fn matches(
        &self,
        block: &Block<'_>,
        row: &Row<'_>,
        schemas: &Schemas,
        contexts: &Contexts,
    ) -> Result<bool> {
        self.0.matches(&Record {
            block,
            row,
            schemas,
            contexts,
        })
    }
}

fn overlaps<T: Ord>(min: T, max: T, op: Op, value: T) -> bool {
    match op {
        Op::Eq => min <= value && max >= value,
        Op::Ne => min != value || max != value,
        Op::Lt => min < value,
        Op::Le => min <= value,
        Op::Gt => max > value,
        Op::Ge => max >= value,
    }
}

/// What is known about a block without reading it.
struct BlockView<'a> {
    entry: &'a Entry,
    summaries: bool,
    index: Option<&'a Probe<'a>>,
}

impl BlockView<'_> {
    fn rules_out(&self, field: &Field<'_>, op: Op, value: &Literal<'_>) -> Option<&'static str> {
        let e = self.entry;
        let (reason, possible) = match field {
            Field::Time => (
                "time",
                value.time().is_none_or(|t| overlaps(e.min, e.max, op, t)),
            ),
            Field::Sequence => (
                "sequence",
                match value {
                    Literal::Int(n, _) => {
                        overlaps(i128::from(e.first), i128::from(e.last), op, i128::from(*n))
                    }
                    Literal::Uint(n, _) => overlaps(e.first, e.last, op, *n),
                    _ => true,
                },
            ),
            Field::Level if self.summaries && e.level_summary => (
                "level_summary",
                value.level().is_none_or(|v| {
                    if op == Op::Ge {
                        e.mask() >> v != 0
                    } else {
                        e.levels
                            .iter()
                            .enumerate()
                            .any(|(i, n)| *n != 0 && op.test((i as u8).cmp(&v)))
                    }
                }),
            ),
            Field::Event if self.summaries && op == Op::Eq && is_text(value) => (
                "event_summary",
                e.names.has_event(value.text()).unwrap_or(true),
            ),
            Field::Service if self.summaries && op == Op::Eq && is_text(value) => (
                "service_summary",
                e.names.has_service(value.text()).unwrap_or(true),
            ),
            _ => return self.index_rules_out(field, op, value),
        };
        (!possible).then_some(reason)
    }

    fn index_rules_out(
        &self,
        field: &Field<'_>,
        op: Op,
        value: &Literal<'_>,
    ) -> Option<&'static str> {
        let index = self.index?;
        match field {
            Field::Attr(name) => {
                if !index.has_attribute(name) {
                    return Some("attribute_absent");
                }
                let literal = match value {
                    Literal::Null => sidecar::Literal::Null,
                    Literal::Bool(_) => sidecar::Literal::Bool,
                    Literal::Text(text) => sidecar::Literal::Text(text),
                    number => sidecar::Literal::Number(number.float()?, number.text()),
                };
                let side = match op {
                    Op::Eq => {
                        return (!index.equals(name, literal)).then_some("attribute_filter");
                    }
                    Op::Ne => return None,
                    Op::Lt | Op::Le => Side::Below,
                    Op::Gt | Op::Ge => Side::Above,
                };
                let sidecar::Literal::Number(number, _) = literal else {
                    return None;
                };
                (!index.reaches(name, side, number)).then_some("attribute_range")
            }
            _ if op == Op::Eq && is_text(value) => {
                let lower = value.text().to_ascii_lowercase();
                let key = match field {
                    Field::Trace => Key::Trace(&lower),
                    Field::Operation => Key::Operation(value.text()),
                    Field::Correlation => Key::Correlation(value.text()),
                    Field::ExceptionType => Key::Exception(value.text()),
                    _ => return None,
                };
                (!index.link(key)).then_some("id_filter")
            }
            _ => None,
        }
    }
}

/// Literals that compare with text (by the way they were written).
fn is_text(value: &Literal<'_>) -> bool {
    !matches!(value, Literal::Null | Literal::Bool(_))
}

impl Expr<'_> {
    fn rules_out(&self, block: &BlockView<'_>) -> Option<&'static str> {
        match self {
            Self::And(parts) => parts.iter().find_map(|part| part.rules_out(block)),
            Self::Or(parts) => {
                let mut reason = None;
                for part in parts {
                    reason = Some(part.rules_out(block)?);
                }
                reason
            }
            Self::Compare(field, op, value) => block.rules_out(field, *op, value),
            Self::In(field, values) => {
                let mut reason = None;
                for value in values {
                    reason = Some(block.rules_out(field, Op::Eq, value)?);
                }
                reason
            }
            Self::Exists(Field::Attr(name)) | Self::Match(Field::Attr(name), ..) => block
                .index
                .filter(|index| !index.has_attribute(name))
                .map(|_| "attribute_absent"),
            _ => None,
        }
    }

    fn rules_out_segment(&self, bloom: &crate::index::Bloom) -> bool {
        // The footer's filter predates the block index and has its own key format (llog-format-v0.md, 7.2).
        let absent = |field: &Field<'_>, value: &Literal<'_>| {
            let lower = value.text().to_ascii_lowercase();
            let (kind, text) = match field {
                Field::Trace => (b't', lower.as_str()),
                Field::Operation => (b'o', value.text()),
                Field::Correlation => (b'c', value.text()),
                _ => return false,
            };
            is_text(value) && !bloom.may_contain(super::wire::link_hash(kind, text))
        };
        match self {
            Self::And(parts) => parts.iter().any(|part| part.rules_out_segment(bloom)),
            Self::Or(parts) => parts.iter().all(|part| part.rules_out_segment(bloom)),
            Self::Compare(field, Op::Eq, value) => absent(field, value),
            Self::In(field, values) => values.iter().all(|value| absent(field, value)),
            _ => false,
        }
    }

    fn uses_block_index(&self) -> bool {
        match self {
            Self::And(parts) | Self::Or(parts) => parts.iter().any(Self::uses_block_index),
            Self::Compare(field, op, _) => match field {
                Field::Attr(_) => true,
                Field::Trace | Field::Operation | Field::Correlation | Field::ExceptionType => {
                    *op == Op::Eq
                }
                _ => false,
            },
            Self::In(field, _) => matches!(
                field,
                Field::Attr(_)
                    | Field::Trace
                    | Field::Operation
                    | Field::Correlation
                    | Field::ExceptionType
            ),
            Self::Exists(Field::Attr(_)) | Self::Match(Field::Attr(_), ..) => true,
            _ => false,
        }
    }

    fn explain(&self, negated: bool, out: &mut Vec<(String, &'static str)>) {
        let (text, index) = match self {
            Self::True => return,
            Self::And(parts) | Self::Or(parts) => {
                for part in parts {
                    part.explain(negated, out);
                }
                return;
            }
            Self::Not(part) => return part.explain(true, out),
            Self::Compare(field, op, value) => (
                format!("{field:?} {op:?} {}", value.text()),
                match (field, op) {
                    (Field::Time, _) => "time range of each block",
                    (Field::Sequence, _) => "sequence range of each block",
                    (Field::Level, _) => "severity summary of each block",
                    (Field::Event | Field::Service, Op::Eq) => "name summary of each block",
                    (Field::Trace | Field::Operation | Field::Correlation, Op::Eq) => {
                        "id filter of the segment, then of each block"
                    }
                    (Field::ExceptionType, Op::Eq) => "id filter of each block",
                    (Field::Attr(_), Op::Eq) => "attribute names, ranges and filter of each block",
                    (Field::Attr(_), Op::Ne) => "attribute names of each block",
                    (Field::Attr(_), _) => "attribute names and ranges of each block",
                    _ => "none: no index covers this comparison",
                },
            ),
            Self::In(field, values) => (
                format!("{field:?} IN ({} values)", values.len()),
                match field {
                    Field::Event | Field::Service => "name summary of each block",
                    Field::Level => "severity summary of each block",
                    Field::Time | Field::Sequence => "range of each block",
                    Field::Trace | Field::Operation | Field::Correlation => {
                        "id filter of the segment, then of each block"
                    }
                    Field::ExceptionType => "id filter of each block",
                    Field::Attr(_) => "attribute names, ranges and filter of each block",
                    _ => "none: no index covers this field",
                },
            ),
            Self::Exists(field) | Self::Match(field, ..) => (
                match self {
                    Self::Exists(_) => format!("EXISTS {field:?}"),
                    _ => format!("{field:?} contains or starts with text"),
                },
                match field {
                    Field::Attr(_) => "attribute names of each block",
                    _ => "none: candidate records are read",
                },
            ),
        };
        out.push((
            text,
            if negated {
                "none: a negated condition does not rule out blocks"
            } else {
                index
            },
        ));
    }

    fn matches(&self, record: &Record<'_, '_>) -> Result<bool> {
        Ok(match self {
            Self::True => true,
            Self::And(parts) => {
                for part in parts {
                    if !part.matches(record)? {
                        return Ok(false);
                    }
                }
                true
            }
            Self::Or(parts) => {
                for part in parts {
                    if part.matches(record)? {
                        return Ok(true);
                    }
                }
                false
            }
            Self::Not(expr) => !expr.matches(record)?,
            Self::Exists(field) => record.value(field)?.is_some(),
            Self::Compare(field, op, value) => record.compare(field, *op, value)?,
            Self::In(field, values) => {
                for value in values {
                    if record.compare(field, Op::Eq, value)? {
                        return Ok(true);
                    }
                }
                false
            }
            Self::Match(field, prefix, value) => {
                record.text_match(field, &value.substring(), *prefix)?
            }
        })
    }
}

struct Record<'a, 'b> {
    block: &'a Block<'b>,
    row: &'a Row<'b>,
    schemas: &'a Schemas,
    contexts: &'a Contexts,
}

enum Cell<'a> {
    Text(Cow<'a, str>),
    Uint(u64),
    Time(i64),
    Level(u8),
    Wire(WireValue<'a>),
}

impl<'a, 'b: 'a> Record<'a, 'b> {
    fn value(&self, field: &Field<'_>) -> Result<Option<Cell<'_>>> {
        let row = self.row;
        let block = self.block;
        Ok(match field {
            Field::Time => Some(Cell::Time(row.timestamp)),
            Field::Level => Some(Cell::Level(row.severity)),
            Field::Sequence => Some(Cell::Uint(row.sequence)),
            Field::Event => row
                .effective_event(self.schemas)
                .map(|s| Cell::Text(Cow::Borrowed(s))),
            Field::EventId => {
                let id = row.effective_id(self.schemas);
                (id != 0).then_some(Cell::Uint(u64::from(id)))
            }
            Field::Service => {
                store::service(self.contexts, row.context).map(|s| Cell::Text(Cow::Borrowed(s)))
            }
            Field::Body => block.body(row).map(Cell::Wire),
            Field::Attr(name) => block.attribute(row, self.schemas, name)?.map(Cell::Wire),
            Field::Context(name) => {
                super::wire::context_attribute(self.contexts, row.context, name)?.map(Cell::Wire)
            }
            Field::Trace => block
                .trace_id(row)
                .map(|id| Cell::Text(Cow::Owned(super::hex(&id)))),
            Field::Span => block
                .span_id(row)
                .map(|id| Cell::Text(Cow::Owned(format!("{id:016x}")))),
            Field::Operation => block
                .operation(row, 0)
                .map(|s| Cell::Text(Cow::Borrowed(s))),
            Field::ParentOperation => block
                .operation(row, 1)
                .map(|s| Cell::Text(Cow::Borrowed(s))),
            Field::Correlation => block
                .operation(row, 2)
                .map(|s| Cell::Text(Cow::Borrowed(s))),
            Field::ExceptionType => block
                .exception_type(row)?
                .map(|s| Cell::Text(Cow::Borrowed(s))),
            Field::ExceptionMessage => block.exception_message(row)?.map(Cell::Wire),
            Field::Text => None,
        })
    }

    fn compare(&self, field: &Field<'_>, op: Op, value: &Literal<'_>) -> Result<bool> {
        if *field == Field::Text {
            return Ok(op == Op::Eq && self.text_match(field, &value.substring(), false)?);
        }
        let Some(cell) = self.value(field)? else {
            return Ok(false);
        };
        if matches!(value, Literal::Null) {
            let null = matches!(&cell, Cell::Wire(w) if w.tag == 0);
            return Ok(op == Op::Eq && null || op == Op::Ne && !null);
        }
        let order = match cell {
            Cell::Level(n) => value.level().map(|wanted| n.cmp(&wanted)),
            Cell::Time(n) => value.time().map(|wanted| n.cmp(&wanted)),
            Cell::Uint(n) => compare_uint(n, value),
            Cell::Text(s) if matches!(field, Field::Trace | Field::Span) => {
                Some(ordinal(&s, &value.text().to_ascii_lowercase()))
            }
            Cell::Text(s) => compare_string(&s, value),
            Cell::Wire(w) => compare_wire(w, value)?,
        };
        Ok(order.map_or(op == Op::Ne, |order| op.test(order)))
    }

    fn text_match(&self, field: &Field<'_>, needle: &str, prefix: bool) -> Result<bool> {
        let matcher = TextMatch { needle, prefix };
        if *field == Field::Text {
            if self
                .row
                .effective_event(self.schemas)
                .is_some_and(|s| matcher.matches(s))
            {
                return Ok(true);
            }
            if let Some(body) = self.block.body(self.row)
                && matcher.wire(body, 0)?
            {
                return Ok(true);
            }
            let mut matched = false;
            self.block.attributes(self.row, self.schemas, |_, value| {
                if !matched {
                    matched = matcher.wire(value, 0)?;
                }
                Ok(())
            })?;
            if matched {
                return Ok(true);
            }
            return self.block.exception_text(self.row, |s| matcher.matches(s));
        }
        Ok(match self.value(field)? {
            Some(Cell::Text(s)) => matcher.matches(&s),
            Some(Cell::Uint(n)) => matcher.matches(&n.to_string()),
            Some(Cell::Level(n)) => matcher.matches(&n.to_string()),
            Some(Cell::Time(n)) => matcher.matches(&super::time_text(n)),
            Some(Cell::Wire(w)) => matcher.wire(w, 0)?,
            None => false,
        })
    }
}

fn compare_string(s: &str, value: &Literal<'_>) -> Option<Ordering> {
    (!matches!(value, Literal::Bool(_) | Literal::Null)).then(|| ordinal(s, value.text()))
}

fn ordinal(left: &str, right: &str) -> Ordering {
    if left.is_ascii() && right.is_ascii() {
        left.cmp(right)
    } else {
        left.encode_utf16().cmp(right.encode_utf16())
    }
}

fn float_cmp(left: f64, right: f64) -> Ordering {
    left.partial_cmp(&right)
        .unwrap_or_else(|| right.is_nan().cmp(&left.is_nan()))
}

fn compare_uint(left: u64, value: &Literal<'_>) -> Option<Ordering> {
    match value {
        Literal::Int(right, _) => Some(i128::from(left).cmp(&i128::from(*right))),
        Literal::Uint(right, _) => Some(left.cmp(right)),
        Literal::Float(right, _) => Some(float_cmp(left as f64, *right)),
        _ => None,
    }
}

fn compare_wire(w: WireValue<'_>, value: &Literal<'_>) -> Result<Option<Ordering>> {
    let mut bytes = Bytes(w.payload);
    Ok(match w.tag {
        0 => None,
        1 | 2 => {
            if let Literal::Bool(b) = value {
                Some((w.tag == 2).cmp(b))
            } else {
                None
            }
        }
        3 => {
            let n = bytes.signed()?;
            match value {
                Literal::Int(other, _) => Some(n.cmp(other)),
                Literal::Uint(other, _) => Some((n.max(0) as u64).cmp(other)),
                Literal::Float(other, _) => Some(float_cmp(n as f64, *other)),
                _ => None,
            }
        }
        4 => compare_uint(bytes.var()?, value),
        5 => value
            .float()
            .map(|n| float_cmp(f64::from_le_bytes(w.payload[..8].try_into().unwrap()), n)),
        6 | 14 | 15 => compare_string(&w.display()?, value),
        10 => value
            .time()
            .map(|t| bytes.signed().map(|s| s.cmp(&t)))
            .transpose()?,
        11 => {
            if let Literal::Int(n, _) = value {
                Some(bytes.signed()?.cmp(n))
            } else {
                None
            }
        }
        12 => uuid(value.text()).map(|other| w.payload.cmp(&other)),
        13 => {
            let actual = w.display()?;
            match value {
                Literal::Int(n, _) => decimal_cmp(&actual, &n.to_string()),
                Literal::Float(n, text) => decimal_cmp(&actual, text)
                    .or_else(|| actual.parse().ok().map(|v| float_cmp(v, *n))),
                _ => None,
            }
        }
        _ => Some(ordinal(&w.display()?, value.text())),
    })
}

pub fn uuid(s: &str) -> Option<[u8; 16]> {
    let s = s.trim().trim_matches(['{', '}', '(', ')']);
    let mut digits = [0u8; 32];
    let mut count = 0;
    for b in s.bytes().filter(|&b| b != b'-') {
        *digits.get_mut(count)? = (b as char).to_digit(16)? as u8;
        count += 1;
    }
    (count == 32).then(|| std::array::from_fn(|i| digits[i * 2] << 4 | digits[i * 2 + 1]))
}

fn decimal_cmp(left: &str, right: &str) -> Option<Ordering> {
    fn parts(s: &str) -> Option<(bool, Vec<u8>, i32)> {
        let (s, neg) = s.strip_prefix('-').map_or((s, false), |n| (n, true));
        let (base, exp) = s
            .split_once(['e', 'E'])
            .map_or(Some((s, 0)), |(s, e)| Some((s, e.parse::<i32>().ok()?)))?;
        let (whole, frac) = base.split_once('.').unwrap_or((base, ""));
        let mut digits: Vec<_> = whole.bytes().chain(frac.bytes()).collect();
        if digits.is_empty() || digits.iter().any(|d| !d.is_ascii_digit()) {
            return None;
        }
        let lead = digits.iter().take_while(|&&b| b == b'0').count();
        if lead == digits.len() {
            return Some((false, Vec::new(), i32::MIN));
        }
        let size = (whole.len() as i32 - lead as i32).checked_add(exp)?;
        digits.drain(..lead);
        while digits.last() == Some(&b'0') {
            digits.pop();
        }
        Some((neg, digits, size))
    }
    let (lneg, l, ls) = parts(left)?;
    let (rneg, r, rs) = parts(right)?;
    if lneg != rneg {
        return Some(rneg.cmp(&lneg));
    }
    let order = ls.cmp(&rs).then_with(|| l.cmp(&r));
    Some(if lneg { order.reverse() } else { order })
}

struct TextMatch<'a> {
    needle: &'a str,
    prefix: bool,
}

impl TextMatch<'_> {
    /// False only when the needle is ASCII and holds a byte that no integer or float display contains
    /// (compared ASCII case-insensitively, as `matches` does for ASCII needles).
    fn may_match_number(&self) -> bool {
        !self.needle.is_ascii()
            || self.needle.bytes().all(|b| {
                b.is_ascii_digit()
                    || matches!(
                        b.to_ascii_uppercase(),
                        b'-' | b'+' | b'.' | b'E' | b'N' | b'A' | b'I' | b'F' | b'T' | b'Y'
                    )
            })
    }

    fn matches(&self, s: &str) -> bool {
        if self.needle.is_empty() {
            return true;
        }
        if s.is_ascii() && self.needle.is_ascii() {
            let wanted = self.needle.as_bytes();
            if self.prefix {
                return s
                    .as_bytes()
                    .get(..wanted.len())
                    .is_some_and(|p| p.eq_ignore_ascii_case(wanted));
            }
            return s
                .as_bytes()
                .windows(wanted.len())
                .any(|p| p.eq_ignore_ascii_case(wanted));
        }
        if self.prefix {
            return s
                .chars()
                .zip(self.needle.chars())
                .all(|(a, b)| fold(a) == fold(b))
                && s.chars().count() >= self.needle.chars().count();
        }
        s.char_indices().any(|(i, _)| {
            TextMatch {
                needle: self.needle,
                prefix: true,
            }
            .matches(&s[i..])
        })
    }

    fn wire(&self, value: WireValue<'_>, depth: u8) -> Result<bool> {
        Ok(match value.tag {
            0 => false,
            7 => {
                let mut bytes = Bytes(value.payload);
                let len = bytes.count(1, usize::MAX)?;
                if let Some(text) = super::wire::terminal_text(bytes.take(len)?) {
                    self.matches(&text)
                } else {
                    self.matches(&value.display()?)
                }
            }
            8 | 9 if depth < 8 => {
                let mut matched = false;
                value.items(|nested| {
                    if !matched {
                        matched = self.wire(nested, depth + 1)?;
                    }
                    Ok(())
                })?;
                matched
            }
            // Numbers display only as digits, sign, '.', exponent or NaN/Infinity: skip formatting them when
            // the needle cannot occur in that text.
            3..=5 if !self.may_match_number() => false,
            _ => self.matches(&value.display()?),
        })
    }
}

fn fold(ch: char) -> char {
    let mut mapped = ch.to_uppercase();
    let first = mapped.next().unwrap();
    if mapped.next().is_none() { first } else { ch }
}

pub struct Group<'a>(Field<'a>);

impl<'a> Group<'a> {
    pub fn by_event(&self) -> bool {
        self.0 == Field::Event
    }

    pub fn by_level(&self) -> bool {
        self.0 == Field::Level
    }

    pub fn parse(name: &'a str) -> ParseResult<Self> {
        Ok(Self(Field::parse(name, false)?))
    }

    pub fn key(
        &self,
        block: &Block<'_>,
        row: &Row<'_>,
        schemas: &Schemas,
        contexts: &Contexts,
    ) -> Result<String> {
        let row = Record {
            block,
            row,
            schemas,
            contexts,
        };
        Ok(match row.value(&self.0)? {
            Some(Cell::Text(value)) => value.into_owned(),
            Some(Cell::Uint(value)) => value.to_string(),
            Some(Cell::Level(value)) => super::wire::severity_text(value),
            Some(Cell::Time(value)) => super::time_text(value),
            Some(Cell::Wire(value)) => value.display()?,
            None if matches!(self.0, Field::Event | Field::Service) => "(none)".into(),
            None => "(missing)".into(),
        })
    }

    /// Adds one to this record's group in `counts`. Same key as [`Self::key`], but a text key is looked up borrowed
    /// and copied only when its group is new.
    pub fn count(
        &self,
        block: &Block<'_>,
        row: &Row<'_>,
        schemas: &Schemas,
        contexts: &Contexts,
        counts: &mut std::collections::HashMap<String, u64>,
    ) -> Result<()> {
        let record = Record {
            block,
            row,
            schemas,
            contexts,
        };
        if let Some(Cell::Text(value)) = record.value(&self.0)? {
            if let Some(count) = counts.get_mut(value.as_ref()) {
                *count += 1;
            } else {
                counts.insert(value.into_owned(), 1);
            }
            return Ok(());
        }
        *counts
            .entry(self.key(block, row, schemas, contexts)?)
            .or_default() += 1;
        Ok(())
    }
}
