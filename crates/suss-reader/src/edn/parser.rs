use super::*;

/// Clojure EDN validates the final slash-delimited segment (which may
/// itself be "/"), then constructs the identifier by splitting at the
/// first slash. The stricter source-reader grammar stays separate.
pub(super) fn valid_name(text: &str) -> bool {
    // Validate the whole printed token. A keyword's leading colon can
    // precede an empty namespace when a later slash ends the prefix.
    if matches!(text, "/" | ":/") {
        return true;
    }
    if text.is_empty() || text.starts_with('/') || text.ends_with(':') || text.contains("::") {
        return false;
    }
    if let Some(prefix) = text.strip_suffix("//") {
        return !prefix.ends_with(':');
    }
    match text.rsplit_once('/') {
        None => true,
        Some((prefix, last)) => !prefix.ends_with(':') && !last.is_empty() && !last.as_bytes()[0].is_ascii_digit(),
    }
}

/// Read every EDN value in `source`, in order.
pub fn read_all(source: &str, options: &Options) -> Result<Vec<Value>, Error> {
    let mut parser = Parser::new(source, options)?;
    let mut values = Vec::new();
    loop {
        parser.padding();
        if parser.pos == source.len() {
            return Ok(values);
        }
        if let Some((value, _)) = parser.form(0)? {
            values.push(value);
        }
    }
}

/// Read exactly one EDN value; nothing but whitespace and comments may follow.
pub fn read_one(source: &str, options: &Options) -> Result<Value, Error> {
    let mut values = read_all(source, options)?;
    match values.len() {
        1 => Ok(values.pop().unwrap()),
        0 => Err(failure(source.len()..source.len(), "Expected an EDN value")),
        _ => Err(failure(0..source.len(), "Expected exactly one EDN value")),
    }
}

fn failure(span: Range<usize>, message: impl Into<String>) -> Error {
    Error {
        message: message.into(),
        span: Some(span),
    }
}
fn duplicate(span: Range<usize>, key: &Value) -> Error {
    let printed = match key {
        Value::Instant(value) => value.to_string(),
        Value::Uuid(value) => value.to_string(),
        _ => print(key).unwrap_or_else(|_| format!("{key:?}")),
    };
    failure(span, format!("Duplicate key: {printed}"))
}

/// A data-only parser sharing numeric and delimiter rules with the forms reader.
struct Parser<'s, 'o> {
    source: &'s str,
    bytes: &'s [u8],
    pos: usize,
    options: &'o Options,
    work: u64,
    /// Depth of `#_` forms being read and dropped; an exact numeric
    /// literal there is never a value, so it doesn't fail (#333).
    discarding: usize,
}
type Item = (Value, Range<usize>);

impl<'s> Parser<'s, '_> {
    fn new<'o>(source: &'s str, options: &'o Options) -> Result<Parser<'s, 'o>, Error> {
        // One unit per byte, charged up front so size is bounded before reading.
        let work = options
            .work_allowance
            .checked_sub(source.len() as u64)
            .ok_or_else(|| failure(0..source.len(), "Reader work budget exhausted"))?;
        Ok(Parser {
            source,
            bytes: source.as_bytes(),
            pos: 0,
            options,
            work,
            discarding: 0,
        })
    }
    fn peek_char(&self) -> Option<char> {
        self.source[self.pos..].chars().next()
    }
    fn take_char(&mut self) -> Option<char> {
        let c = self.peek_char()?;
        self.pos += c.len_utf8();
        Some(c)
    }
    fn padding(&mut self) {
        self.skip(true);
    }
    fn skip(&mut self, comments: bool) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if b == b',' || (b < 0x80 && (b as char).is_whitespace()) {
                self.pos += 1;
            } else if comments && b == b';' {
                while let Some(c) = self.take_char() {
                    if matches!(c, '\n' | '\r') {
                        break;
                    }
                }
            } else if b >= 0x80 && self.peek_char().is_some_and(char::is_whitespace) {
                self.take_char();
            } else {
                return;
            }
        }
    }
    fn token(&mut self) -> &'s str {
        let source = self.source;
        let start = self.pos;
        while let Some(&b) = self.bytes.get(self.pos) {
            if b < 0x80 {
                if forms::delimiter(b as char) {
                    break;
                }
                self.pos += 1;
            } else {
                let c = self.peek_char().unwrap();
                if forms::delimiter(c) {
                    break;
                }
                self.pos += c.len_utf8();
            }
        }
        &source[start..self.pos]
    }
    /// The next value that is not discarded.
    fn required(&mut self, depth: usize) -> Result<Item, Error> {
        loop {
            self.padding();
            if self.pos == self.source.len() {
                return Err(failure(self.pos..self.pos, "Expected a form before end of input"));
            }
            if let Some(item) = self.form(depth)? {
                return Ok(item);
            }
        }
    }
    /// Collection items, with their spans only when `spans` is given.
    fn items(
        &mut self,
        start: usize,
        close: u8,
        depth: usize,
        mut spans: Option<&mut Vec<Range<usize>>>,
    ) -> Result<Vec<Value>, Error> {
        let mut items = Vec::new();
        loop {
            self.padding();
            match self.bytes.get(self.pos) {
                None => {
                    return Err(failure(
                        start..self.pos,
                        format!("Unclosed collection; expected {}", close as char),
                    ));
                }
                Some(&b) if b == close => {
                    self.pos += 1;
                    return Ok(items);
                }
                _ => {
                    if let Some((item, span)) = self.form(depth)? {
                        items.push(item);
                        if let Some(spans) = spans.as_mut() {
                            spans.push(span);
                        }
                    }
                }
            }
        }
    }
    /// One form at the current, non-padding position; `None` for a discard.
    fn form(&mut self, depth: usize) -> Result<Option<Item>, Error> {
        let start = self.pos;
        self.work = self
            .work
            .checked_sub(1)
            .ok_or_else(|| failure(start..start, "Reader work budget exhausted"))?;
        if depth > self.options.max_depth {
            return Err(failure(start..start + 1, "EDN nesting exceeds the depth limit"));
        }
        let value = stacker::maybe_grow(64 * 1024, 1024 * 1024, || self.form_inner(start, depth))?;
        Ok(value.map(|value| (value, start..self.pos)))
    }
    fn form_inner(&mut self, start: usize, depth: usize) -> Result<Option<Value>, Error> {
        let fail = |parser: &Self, message: &str| Err(failure(start..parser.pos, message));
        let b = self.bytes[start];
        if b < 0x80 && !matches!(b, b'(' | b'[' | b'{' | b')' | b']' | b'}' | b'"' | b'\\' | b'^' | b'\'' | b'`' | b'~' | b'@' | b'#') {
            return self.atom(start).map(Some);
        }
        if b >= 0x80 {
            return self.atom(start).map(Some);
        }
        self.pos += 1;
        Ok(Some(match b {
            b'(' => Value::List(self.items(start, b')', depth + 1, None)?),
            b'[' => Value::Vector(self.items(start, b']', depth + 1, None)?),
            b'{' => self.map(start, depth, None)?,
            b')' | b']' | b'}' => return fail(self, "Unexpected closing delimiter"),
            b'"' => Value::String(self.string(start)?),
            b'\\' => Value::String(self.character(start)?),
            b'^' => self.metadata(depth)?,
            b'#' => return self.dispatch(start, depth),
            _ => return fail(self, "Quote, syntax-quote, unquote and deref syntax are not EDN"),
        }))
    }
    fn atom(&mut self, start: usize) -> Result<Value, Error> {
        let token = self.token();
        let fail = |parser: &Self, message: &str| failure(start..parser.pos, message);
        Ok(match token {
            "nil" => Value::Nil,
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            token if token.starts_with(':') => {
                if token.starts_with("::") {
                    return Err(fail(self, "Auto-resolved keywords require namespace resolution"));
                }
                if !valid_name(token) {
                    return Err(fail(self, "Invalid keyword"));
                }
                Value::Keyword(Keyword::parse(&token[1..]))
            }
            token if forms::numeric_start(token) => {
                match forms::number(token).map_err(|message| fail(self, message))? {
                    forms::NumberToken::Double(value) => Value::Number(value),
                    forms::NumberToken::Long(value) => Value::Long(value),
                    forms::NumberToken::Exact(forms::ExactNumber { value: forms::ExactValue::Integer { value, .. }, .. }) => Value::BigInt(value),
                    forms::NumberToken::Exact(forms::ExactNumber { value: forms::ExactValue::Ratio { numerator, denominator }, .. }) => Value::Ratio(num_rational::BigRational::new(numerator, denominator)),
                    forms::NumberToken::Exact(forms::ExactNumber { value: forms::ExactValue::Decimal { unscaled, scale }, .. }) => Value::Decimal { unscaled, scale },
                }
            }
            token => {
                if !valid_name(token) {
                    return Err(fail(self, "Invalid symbol"));
                }
                Value::Symbol(Symbol::parse(token))
            }
        })
    }
    fn map(&mut self, start: usize, depth: usize, namespace: Option<&str>) -> Result<Value, Error> {
        let mut spans = Vec::new();
        let items = self.items(start, b'}', depth + 1, Some(&mut spans))?;
        if items.len() % 2 != 0 {
            return Err(failure(start..self.pos, "Map requires an even number of forms"));
        }
        let mut map = BTreeMap::new();
        let mut identities = BTreeSet::new();
        let mut items = items.into_iter();
        let mut spans = spans.into_iter().step_by(2);
        while let (Some(key), Some(value), Some(key_span)) = (items.next(), items.next(), spans.next()) {
            let key = if let Some(ns) = namespace {
                self.qualify_key(ns, key, &key_span)?
            } else {
                key
            };
            if !identities.insert(reader_key(&key)) {
                return Err(duplicate(key_span, &key));
            }
            match map.entry(key) {
                btree_map::Entry::Vacant(entry) => {
                    entry.insert(value);
                }
                btree_map::Entry::Occupied(entry) => {
                    return Err(duplicate(key_span, entry.key()));
                }
            }
        }
        Ok(Value::Map(map))
    }

    fn qualify_key(&mut self, ns: &str, key: Value, span: &Range<usize>) -> Result<Value, Error> {
        let (namespace, name, keyword) = match key.unmeta() {
            Value::Keyword(k) => (&k.namespace, &k.name, true),
            Value::Symbol(s) => (&s.namespace, &s.name, false),
            _ => return Ok(key),
        };
        let namespace = match namespace.as_deref() {
            // Repeating a long namespace across many short keys can expand
            // the input quadratically. Charge the extra bytes before copying.
            None => {
                self.work = self.work.checked_sub(ns.len() as u64)
                    .ok_or_else(|| failure(span.clone(), "Reader work budget exhausted"))?;
                Some(ns.to_owned())
            }
            Some("_") => None,
            Some(_) => return Ok(key),
        };
        let name = name.clone();
        Ok(if keyword {
            Value::Keyword(Keyword { namespace, name })
        } else {
            Value::Symbol(Symbol { namespace, name })
        })
    }

    fn namespaced_map(&mut self, start: usize, depth: usize) -> Result<Value, Error> {
        self.pos += 1; // colon
        self.padding();
        let ns = self.token();
        if !valid_name(ns) || forms::numeric_start(ns) || (ns != "/" && ns.contains('/'))
            || ns.starts_with([':', '#', '\''])
            || matches!(ns, "nil" | "true" | "false")
        {
            return Err(failure(start..self.pos, "Namespaced map must specify a valid namespace"));
        }
        self.skip(false);
        if self.take_char() != Some('{') {
            return Err(failure(start..self.pos, "Namespaced map must specify a map"));
        }
        self.map(start, depth, Some(ns))
    }

    fn dispatch(&mut self, start: usize, depth: usize) -> Result<Option<Value>, Error> {
        let fail = |parser: &Self, message: &str| Err(failure(start..parser.pos, message));
        match self.peek_char() {
            Some('^') => {
                self.pos += 1;
                self.metadata(depth).map(Some)
            }
            Some(':') => self.namespaced_map(start, depth).map(Some),
            Some('{') => {
                self.pos += 1;
                let mut set = BTreeSet::new();
                let mut identities = BTreeSet::new();
                let mut spans = Vec::new();
                let items = self.items(start, b'}', depth + 1, Some(&mut spans))?;
                for (item, span) in items.into_iter().zip(spans) {
                    if !identities.insert(reader_key(&item)) {
                        return Err(duplicate(span, &item));
                    }
                    if let Some(item) = set.replace(item) {
                        return Err(duplicate(span, &item));
                    }
                }
                Ok(Some(Value::Set(set)))
            }
            Some('_') => {
                // Still read, so its tags are checked, as `clojure.edn` does.
                self.pos += 1;
                self.discarding += 1;
                let read = self.required(depth + 1);
                self.discarding -= 1;
                read?;
                Ok(None)
            }
            Some('#') => {
                self.pos += 1;
                Ok(Some(Value::Number(match self.token() {
                    "Inf" => f64::INFINITY,
                    "-Inf" => f64::NEG_INFINITY,
                    "NaN" => f64::NAN,
                    _ => return fail(self, "Unknown symbolic numeric literal"),
                })))
            }
            Some(c @ ('(' | '\'' | '?')) => {
                self.pos += 1;
                fail(self, match c {
                    '(' => "Anonymous function syntax is not EDN",
                    '\'' => "Var syntax is not EDN",
                    _ => "Reader conditionals are not EDN",
                })
            }
            Some(c) if c.is_alphabetic() => {
                let token = self.token();
                if matches!(token, "nil" | "true" | "false") {
                    return fail(self, "Reader tag must be a symbol");
                }
                if !valid_name(token) {
                    return fail(self, "Invalid tag");
                }
                let tag = Symbol::parse(token);
                let (value, _) = self.required(depth + 1)?;
                let value = self.tagged(&tag, value).map_err(|message| failure(start..self.pos, message))?;
                Ok(Some(value))
            }
            _ => {
                self.take_char();
                fail(self, "Unsupported reader dispatch")
            }
        }
    }
    fn metadata(&mut self, depth: usize) -> Result<Value, Error> {
        let (meta, meta_span) = self.required(depth + 1)?;
        let entries = match meta {
            // Metadata on the metadata map is dropped, as Clojure's reader does.
            Value::Map(entries) => entries,
            Value::Meta(map, _) if matches!(*map, Value::Map(_)) => {
                let Value::Map(entries) = *map else { unreachable!() };
                entries
            }
            Value::Keyword(keyword) => BTreeMap::from([(Value::Keyword(keyword), Value::Bool(true))]),
            tag @ (Value::Symbol(_) | Value::String(_)) => BTreeMap::from([(Value::keyword("tag"), tag)]),
            _ => return Err(failure(meta_span, "Metadata must be a keyword, symbol, string or map (code also accepts vectors)")),
        };
        let (target, target_span) = self.required(depth + 1)?;
        if check_meta_target(target.unmeta()).is_err() {
            return Err(failure(target_span, "Metadata requires a symbol or collection"));
        }
        // This, the outer `^`, wins over the target's own metadata, as
        // Clojure's reader merges it last.
        Ok(match target {
            Value::Meta(value, mut existing) => {
                existing.extend(entries);
                Value::Meta(value, existing)
            }
            target if entries.is_empty() => target,
            target => Value::Meta(Box::new(target), entries),
        })
    }
    fn string(&mut self, start: usize) -> Result<String, Error> {
        let mut out = String::new();
        let mut high: Option<u16> = None;
        let mut valid = true;
        loop {
            let run = self.pos;
            while let Some(&b) = self.bytes.get(self.pos) {
                if b == b'"' || b == b'\\' {
                    break;
                }
                self.pos += 1;
            }
            if self.pos > run {
                valid &= high.take().is_none();
                out.push_str(&self.source[run..self.pos]);
            }
            match self.bytes.get(self.pos) {
                None => return Err(failure(start..self.pos, "Unclosed string")),
                Some(b'"') => {
                    self.pos += 1;
                    if !valid || high.is_some() {
                        return Err(failure(start..self.pos, "EDN strings must be valid Unicode"));
                    }
                    return Ok(out);
                }
                Some(_) => {
                    let unit = self.escape()?;
                    match (high.take(), unit) {
                        (None, 0xd800..=0xdbff) => high = Some(unit),
                        (Some(first), 0xdc00..=0xdfff) => {
                            let scalar = 0x10000 + ((u32::from(first) - 0xd800) << 10) + (u32::from(unit) - 0xdc00);
                            out.push(char::from_u32(scalar).unwrap());
                        }
                        (Some(_), _) | (None, 0xdc00..=0xdfff) => valid = false,
                        (None, unit) => out.push(char::from_u32(unit.into()).unwrap()),
                    }
                }
            }
        }
    }
    /// One escape after its backslash, as the forms reader decodes it.
    fn escape(&mut self) -> Result<u16, Error> {
        let escape_start = self.pos;
        self.pos += 1;
        let fail = |parser: &Self, message: &str| failure(escape_start..parser.pos, message);
        Ok(match self.take_char() {
            Some('n') => 10,
            Some('r') => 13,
            Some('t') => 9,
            Some('b') => 8,
            Some('f') => 12,
            Some('"') => 34,
            Some('\\') => 92,
            Some('u') => {
                let mut unit = 0;
                for _ in 0..4 {
                    let digit = self
                        .take_char()
                        .and_then(|c| c.to_digit(16))
                        .ok_or_else(|| fail(self, "Unicode escape requires four hexadecimal digits"))?;
                    unit = unit * 16 + digit as u16;
                }
                unit
            }
            Some(c @ '0'..='7') => {
                let mut unit = c as u16 - '0' as u16;
                for _ in 0..2 {
                    match self.peek_char() {
                        Some(c @ '0'..='7') => {
                            self.pos += 1;
                            unit = unit * 8 + c as u16 - '0' as u16;
                        }
                        Some(c) if !forms::delimiter(c) && !matches!(c, '#' | '\'') => {
                            self.take_char();
                            return Err(fail(self, "Invalid octal escape digit"));
                        }
                        _ => break,
                    }
                }
                if unit > 255 {
                    return Err(fail(self, "Octal escape exceeds one byte"));
                }
                unit
            }
            _ => return Err(fail(self, "Invalid string escape")),
        })
    }
    fn character(&mut self, start: usize) -> Result<String, Error> {
        let fail = |parser: &Self, message: &str| failure(start..parser.pos, message);
        let first = self.take_char().ok_or_else(|| fail(self, "Missing character literal"))?;
        if forms::delimiter(first) {
            return Ok(first.into());
        }
        let token_start = self.pos - first.len_utf8();
        self.token();
        let token = &self.source[token_start..self.pos];
        let unit = match token {
            "newline" => 10,
            "return" => 13,
            "tab" => 9,
            "space" => 32,
            "backspace" => 8,
            "formfeed" => 12,
            _ if token.starts_with('u') && token.len() == 5 => u16::from_str_radix(&token[1..], 16)
                .map_err(|_| fail(self, "Invalid Unicode character literal"))?,
            _ if token.starts_with('o') && (2..=4).contains(&token.len()) => {
                let unit = u16::from_str_radix(&token[1..], 8)
                    .map_err(|_| fail(self, "Invalid octal character literal"))?;
                if unit > 255 {
                    return Err(fail(self, "Octal character exceeds one byte"));
                }
                unit
            }
            _ if token.encode_utf16().count() == 1 => token.encode_utf16().next().unwrap(),
            _ => return Err(fail(self, "Character literal requires one UTF-16 unit")),
        };
        match char::from_u32(unit.into()) {
            Some(c) => Ok(c.into()),
            None => Err(fail(self, "Surrogate character literal is unsupported; use a string")),
        }
    }
    fn tagged(&self, tag: &Symbol, value: Value) -> Result<Value, String> {
        if let Some(reader) = self.options.readers.get(tag) {
            return reader(value);
        }
        if tag.namespace.is_none() && tag.name == "inst" {
            return match value.unmeta() {
                Value::String(text) => crate::instant::Instant::parse(text)
                    .map(Value::Instant).map_err(str::to_owned),
                _ => Err("#inst data reader expected string".into()),
            };
        }
        if tag.namespace.is_none() && tag.name == "uuid" {
            return match value.unmeta() {
                Value::String(text) => crate::uuid::Uuid::parse(&text.encode_utf16().collect::<Vec<_>>())
                    .map(Value::Uuid).map_err(|error| error.to_string()),
                _ => Err("#uuid data reader expected string".into()),
            };
        }
        if tag.namespace.as_deref() == Some("suss") && tag.name == "biginteger" {
            let number = match value.unmeta() {
                Value::String(s) => forms::ExactNumber::biginteger_text(s),
                _ => None,
            }.ok_or("BigInteger literal expects a decimal string.")?;
            let forms::ExactValue::Integer { value, .. } = number.value else { unreachable!() };
            return Ok(Value::BigInteger(value));
        }
        if tag.namespace.is_none() && tag.name == "queue" {
            return match value.unmeta() {
                Value::Vector(_) => Ok(Value::Tagged(tag.clone(), Box::new(value))),
                _ => Err("Queue literal expects a vector for its elements.".into()),
            };
        }
        match &self.options.default {
            Some(default) => default(tag, value),
            None => Err(format!("No reader function for tag {tag}")),
        }
    }
}
