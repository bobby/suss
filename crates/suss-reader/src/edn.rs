//! Canonical EDN for tooling data (#299): a value model, a deterministic
//! printer and the `suss.edn` reading contract, following `clojure.edn`.
//!
//! Reading parses EDN directly, with the forms reader's lexical rules and
//! messages. Code-only syntax (quote sugar, syntax quote, `#()`, `#'`, reader
//! conditionals) is an error at its span. Tags are an error unless built in
//! (`#queue`, `#suss/biginteger`) or handled by [`Options::readers`] or
//! [`Options::default`].
//! Input size is bounded by [`Options::work_allowance`] and nesting by
//! [`Options::max_depth`].
//!
//! Printing is canonical: map and set entries in [`Value`]'s total order,
//! shortest round-trip numbers and one string escaping, so equal values print
//! byte-identically in every process.
use crate::forms;
use crate::{Keyword, ParseError, Symbol};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, HashMap, btree_map},
    ops::Range,
};

mod parser;
pub use parser::{read_all, read_one};
pub mod source;
pub mod serde;
pub use self::serde::{from_str, from_value, to_string, to_string_pretty, to_value};

/// EDN data. Characters read as one-character strings, as Suss represents
/// them. Equality and order are structural and total: numbers compare by
/// their binary64 bits' total order (so `##NaN` equals itself and `-0.0` is
/// not `0.0`), lists and vectors differ, and metadata is ignored, as in
/// Clojure. Exact integer/ratio categories are retained as tooling data, rather
/// than applying the runtime's cross-category numeric equality. Their canonical
/// category/value order follows the existing categories.
#[derive(Debug, Clone)]
pub enum Value {
    Nil,
    Bool(bool),
    /// A double.
    Number(f64),
    Long(i64),
    BigInt(num_bigint::BigInt),
    /// BigInteger projection, canonically carried as #suss/biginteger "digits".
    BigInteger(num_bigint::BigInt),
    /// A normalized non-integral ratio. Integral values use BigInt.
    Ratio(num_rational::BigRational),
    /// Exact BigDecimal storage. Preserve scale even for numerically equal values.
    Decimal { unscaled: num_bigint::BigInt, scale: i32 },
    String(String),
    Instant(crate::instant::Instant),
    Uuid(crate::uuid::Uuid),
    Keyword(Keyword),
    Symbol(Symbol),
    List(Vec<Value>),
    Vector(Vec<Value>),
    Map(BTreeMap<Value, Value>),
    Set(BTreeSet<Value>),
    Tagged(Symbol, Box<Value>),
    /// A symbol, collection or tagged value with non-empty metadata.
    Meta(Box<Value>, BTreeMap<Value, Value>),
}

impl Value {
    /// A keyword from its printed name, `name` or `ns/name`, without the colon.
    pub fn keyword(name: &str) -> Self {
        Value::Keyword(Keyword::parse(name))
    }
    /// This value without its metadata.
    pub fn unmeta(&self) -> &Value {
        let mut value = self;
        while let Value::Meta(inner, _) = value {
            value = inner;
        }
        value
    }
    fn rank(&self) -> u8 {
        match self {
            Value::Nil => 0,
            Value::Bool(_) => 1,
            Value::Number(_) | Value::Long(_) => 2,
            Value::String(_) => 3,
            Value::Keyword(_) => 4,
            Value::Symbol(_) => 5,
            Value::List(_) => 6,
            Value::Vector(_) => 7,
            Value::Map(_) => 8,
            Value::Set(_) => 9,
            Value::Tagged(..) => 10,
            Value::Meta(value, _) => value.rank(),
            Value::BigInt(_) => 11,
            Value::Ratio(_) => 12,
            Value::BigInteger(_) => 13,
            Value::Instant(_) => 16,
            Value::Uuid(_) => 14,
            Value::Decimal { .. } => 15,
        }
    }
}

fn symbol_cmp(a: &Symbol, b: &Symbol) -> Ordering {
    (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name))
}

/// Reader key identity coalesces Long/BigInt values even inside collection
/// keys. The tooling value itself keeps its numeric category for printing.
fn reader_key(value: &Value) -> Value {
    use num_traits::ToPrimitive;
    stacker::maybe_grow(64 * 1024, 1024 * 1024, || match value.unmeta() {
        Value::BigInt(n) | Value::BigInteger(n) => n.to_i64().map(Value::Long).unwrap_or_else(|| Value::BigInt(n.clone())),
        Value::Decimal { unscaled, scale } => decimal_identity(unscaled, *scale),
        Value::List(items) => Value::List(items.iter().map(reader_key).collect()),
        Value::Vector(items) => Value::Vector(items.iter().map(reader_key).collect()),
        Value::Map(items) => Value::Map(items.iter().map(|(k,v)| (reader_key(k), reader_key(v))).collect()),
        Value::Set(items) => Value::Set(items.iter().map(reader_key).collect()),
        _ => value.clone(),
    })
}

fn decimal_identity(unscaled: &num_bigint::BigInt, scale: i32) -> Value {
    if unscaled.sign() == num_bigint::Sign::NoSign {
        return Value::Decimal { unscaled: unscaled.clone(), scale: 0 };
    }
    let text = unscaled.to_string();
    // Clamp at the representable scale floor. Equivalent inputs then retain
    // the same coefficient at that floor without overflowing an i32 scale.
    let available = usize::try_from(i64::from(scale) - i64::from(i32::MIN))
        .unwrap_or(usize::MAX);
    let removed = text.bytes().rev().take_while(|&b| b == b'0').count().min(available);
    let unscaled = num_bigint::BigInt::parse_bytes(text[..text.len() - removed].as_bytes(), 10)
        .expect("nonzero BigInt digits remain after stripping trailing zeros");
    let scale = i32::try_from(i64::from(scale) - removed as i64)
        .expect("trailing-zero removal is clamped to the scale range");
    Value::Decimal { unscaled, scale }
}

fn check_reader_keys<'a>(keys: impl Iterator<Item = &'a Value>) -> Result<(), Error> {
    let mut identities = BTreeSet::new();
    for key in keys {
        if !identities.insert(reader_key(key)) {
            return Err(Error::new("Duplicate numeric key in EDN data"));
        }
    }
    Ok(())
}

impl Ord for Value {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.unmeta(), other.unmeta()) {
            (Value::Keyword(a), Value::Keyword(b)) => {
                (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name))
            }
            (Value::String(a), Value::String(b)) => a.cmp(b),
            (Value::Instant(a), Value::Instant(b)) => a.cmp(b),
            (Value::Uuid(a), Value::Uuid(b)) => a.cmp(b),
            (Value::Number(a), Value::Number(b)) => number_cmp(*a, *b),
            (Value::Long(a), Value::Long(b)) => a.cmp(b),
            (Value::BigInt(a), Value::BigInt(b)) => a.cmp(b),
            (Value::BigInteger(a), Value::BigInteger(b)) => a.cmp(b),
            (Value::Ratio(a), Value::Ratio(b)) => a.cmp(b),
            (Value::Decimal { unscaled: a, scale: s }, Value::Decimal { unscaled: b, scale: t }) => {
                a.cmp(b).then_with(|| s.cmp(t))
            }
            // Only collections recurse, so only they need a growable stack.
            (a, b) => stacker::maybe_grow(64 * 1024, 1024 * 1024, || a.cmp_slow(b)),
        }
    }
}
impl Value {
    fn cmp_slow(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
            (Value::Number(a), Value::Number(b)) => number_cmp(*a, *b),
            (Value::Long(a), Value::Long(b)) => a.cmp(b),
            // A long and a double are different values; order them by value
            // and put the long first when they're numerically equal.
            (Value::Long(a), Value::Number(b)) => number_cmp(*a as f64, *b).then(Ordering::Less),
            (Value::Number(a), Value::Long(b)) => number_cmp(*a, *b as f64).then(Ordering::Greater),
            (Value::String(a), Value::String(b)) => a.cmp(b),
            (Value::Keyword(a), Value::Keyword(b)) => {
                (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name))
            }
            (Value::Symbol(a), Value::Symbol(b)) => symbol_cmp(a, b),
            (Value::List(a), Value::List(b)) | (Value::Vector(a), Value::Vector(b)) => a.cmp(b),
            (Value::Map(a), Value::Map(b)) => a.cmp(b),
            (Value::Set(a), Value::Set(b)) => a.cmp(b),
            (Value::Tagged(t, a), Value::Tagged(u, b)) => {
                symbol_cmp(t, u).then_with(|| a.cmp(b))
            }
            (a, b) => a.rank().cmp(&b.rank()),
        }
    }
}
/// Every NaN is one value, as `##NaN` prints and reads; otherwise total order.
fn number_cmp(a: f64, b: f64) -> Ordering {
    match (a.is_nan(), b.is_nan()) {
        (true, true) => Ordering::Equal,
        _ => a.total_cmp(&b),
    }
}
impl PartialOrd for Value {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Value {}

/// A reading or printing failure. Reading failures carry the byte span of
/// the offending source.
#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    pub message: String,
    pub span: Option<Range<usize>>,
}
impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Error {
            message: message.into(),
            span: None,
        }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.span {
            Some(span) => write!(f, "{} at bytes {}..{}", self.message, span.start, span.end),
            None => f.write_str(&self.message),
        }
    }
}
impl std::error::Error for Error {}
impl From<ParseError> for Error {
    fn from(error: ParseError) -> Self {
        Error {
            message: error.message,
            span: Some(error.span),
        }
    }
}

// ---------------------------------------------------------------------------
// Printing

/// Print `value` canonically on one line, with `, ` between map entries as
/// Clojure's `pr` does. Fails only for values that would not read back: an
/// unreadable symbol, keyword or tag, or metadata on a value that cannot
/// carry it.
pub fn print(value: &Value) -> Result<String, Error> {
    print_with(value, parser::valid_name)
}

// Tooling values can also be emitted as source, whose identifier grammar
// must apply recursively to tag names and metadata as well as ordinary atoms.
fn print_with(value: &Value, valid_name: fn(&str) -> bool) -> Result<String, Error> {
    let mut out = String::new();
    write(&mut out, value, valid_name)?;
    Ok(out)
}

/// Print `value` canonically, breaking collections wider than 80 columns
/// into one entry per line. The layout is a function of the value alone.
pub fn print_pretty(value: &Value) -> Result<String, Error> {
    let mut out = String::new();
    pretty(&mut out, value, 0)?;
    Ok(out)
}

const WIDTH: usize = 80;

/// BigDecimal's plain/scientific spelling, without the EDN M suffix.
fn decimal_text(unscaled: &num_bigint::BigInt, scale: i32) -> String {
    let text = unscaled.to_string();
    let (negative, digits) = match text.strip_prefix('-') {
        Some(digits) => (true, digits),
        None => (false, text.as_str()),
    };
    let exponent = digits.len() as i64 - i64::from(scale) - 1;
    let mut out = String::new();
    if negative { out.push('-'); }
    if scale >= 0 && exponent >= -6 {
        let point = digits.len() as i64 - i64::from(scale);
        if point > 0 {
            let point = point as usize;
            out.push_str(&digits[..point]);
            if point < digits.len() {
                out.push('.');
                out.push_str(&digits[point..]);
            }
        } else {
            out.push_str("0.");
            // The plain-notation condition bounds this padding to five zeros.
            out.extend(std::iter::repeat_n('0', (-point) as usize));
            out.push_str(digits);
        }
    } else {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('E');
        if exponent >= 0 { out.push('+'); }
        out.push_str(&exponent.to_string());
    }
    out
}

fn write(out: &mut String, value: &Value, valid_name: fn(&str) -> bool) -> Result<(), Error> {
    stacker::maybe_grow(64 * 1024, 1024 * 1024, || {
        match value {
            Value::Nil => out.push_str("nil"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(x) => out.push_str(&number(*x)),
            Value::Long(x) => out.push_str(&x.to_string()),
            Value::BigInt(x) => out.push_str(&format!("{x}N")),
            Value::BigInteger(x) => {
                out.push_str("#suss/biginteger ");
                string(out, &x.to_string());
            }
            Value::Ratio(x) => {
                if x.is_integer() {
                    return Err(Error::new("Integral Ratio must be a BigInt"));
                }
                out.push_str(&format!("{}/{}", x.numer(), x.denom()));
            }
            Value::Decimal { unscaled, scale } => {
                out.push_str(&decimal_text(unscaled, *scale));
                out.push('M');
            }
            Value::String(s) => string(out, s),
            Value::Instant(value) => { out.push_str("#inst "); string(out, &value.to_string()); },
            Value::Uuid(value) => { out.push_str("#uuid "); string(out, &value.to_string()); },
            Value::Keyword(k) => out.push_str(&keyword_text(k, valid_name)?),
            Value::Symbol(s) => out.push_str(&symbol_text(s, valid_name)?),
            Value::List(items) => sequence(out, "(", items.iter(), ")", valid_name)?,
            Value::Vector(items) => sequence(out, "[", items.iter(), "]", valid_name)?,
            Value::Set(items) => {
                check_reader_keys(items.iter())?;
                sequence(out, "#{", items.iter(), "}", valid_name)?;
            }
            Value::Map(entries) => {
                check_reader_keys(entries.keys())?;
                out.push('{');
                for (index, (key, value)) in entries.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    write(out, key, valid_name)?;
                    out.push(' ');
                    write(out, value, valid_name)?;
                }
                out.push('}');
            }
            Value::Tagged(tag, value) => {
                out.push('#');
                out.push_str(&tag_text(tag, value, valid_name)?);
                out.push(' ');
                write(out, value, valid_name)?;
            }
            Value::Meta(value, meta) => {
                check_meta_target(value)?;
                out.push('^');
                write(out, &Value::Map(meta.clone()), valid_name)?;
                out.push(' ');
                write(out, value, valid_name)?;
            }
        }
        Ok(())
    })
}
fn sequence<'v>(
    out: &mut String,
    open: &str,
    items: impl Iterator<Item = &'v Value>,
    close: &str,
    valid_name: fn(&str) -> bool,
) -> Result<(), Error> {
    out.push_str(open);
    for (index, item) in items.enumerate() {
        if index > 0 {
            out.push(' ');
        }
        write(out, item, valid_name)?;
    }
    out.push_str(close);
    Ok(())
}

fn pretty(out: &mut String, value: &Value, column: usize) -> Result<(), Error> {
    stacker::maybe_grow(64 * 1024, 1024 * 1024, || {
        let flat = print(value)?;
        if column + flat.chars().count() <= WIDTH {
            out.push_str(&flat);
            return Ok(());
        }
        let items = |out: &mut String, open: &str, items: Vec<&Value>, close: &str| {
            out.push_str(open);
            let inner = column + open.len();
            for (index, item) in items.into_iter().enumerate() {
                if index > 0 {
                    newline(out, inner);
                }
                pretty(out, item, inner)?;
            }
            out.push_str(close);
            Ok(())
        };
        match value {
            Value::List(x) => items(out, "(", x.iter().collect(), ")"),
            Value::Vector(x) => items(out, "[", x.iter().collect(), "]"),
            Value::Set(x) => items(out, "#{", x.iter().collect(), "}"),
            Value::Map(entries) => {
                out.push('{');
                for (index, (key, value)) in entries.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                        newline(out, column + 1);
                    }
                    let key = print(key)?;
                    out.push_str(&key);
                    out.push(' ');
                    pretty(out, value, column + 1 + key.chars().count() + 1)?;
                }
                out.push('}');
                Ok(())
            }
            Value::Tagged(tag, value) => {
                let tag = tag_text(tag, value, parser::valid_name)?;
                out.push('#');
                out.push_str(&tag);
                out.push(' ');
                pretty(out, value, column + tag.chars().count() + 2)
            }
            Value::Meta(value, meta) => {
                check_meta_target(value)?;
                out.push('^');
                pretty(out, &Value::Map(meta.clone()), column + 1)?;
                newline(out, column);
                pretty(out, value, column)
            }
            _ => {
                out.push_str(&flat);
                Ok(())
            }
        }
    })
}
fn newline(out: &mut String, column: usize) {
    out.push('\n');
    out.extend(std::iter::repeat_n(' ', column));
}

fn check_meta_target(value: &Value) -> Result<(), Error> {
    match value {
        Value::Symbol(_)
        | Value::List(_)
        | Value::Vector(_)
        | Value::Map(_)
        | Value::Set(_)
        | Value::Tagged(..) => Ok(()),
        _ => Err(Error::new("Metadata requires a symbol, collection or tagged value")),
    }
}

/// The canonical spelling of a double: `##Inf`, `##-Inf` and `##NaN`, and
/// otherwise Rust's shortest round-trip form, which always has a fraction or
/// an exponent, so it reads back as a double: `1.0`, `-0.0`, `0.1`, `1e300`.
pub fn number(x: f64) -> String {
    if x.is_nan() {
        "##NaN".into()
    } else if x.is_infinite() {
        if x > 0.0 { "##Inf" } else { "##-Inf" }.into()
    } else {
        format!("{x:?}")
    }
}

fn string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c < ' ' || c == '\u{7f}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// A token the reader reads back as one symbol or keyword body.
fn readable_token(text: &str, valid_name: fn(&str) -> bool) -> bool {
    !text.is_empty()
        && !text.chars().any(forms::delimiter)
        && !text.starts_with(['#', '\'', ':'])
        && !forms::numeric_start(text)
        && valid_name(text)
}
fn qualified(namespace: &Option<String>, name: &str) -> String {
    match namespace {
        Some(namespace) => format!("{namespace}/{name}"),
        None => name.to_owned(),
    }
}
fn symbol_text(symbol: &Symbol, valid_name: fn(&str) -> bool) -> Result<String, Error> {
    let text = qualified(&symbol.namespace, &symbol.name);
    if readable_token(&text, valid_name)
        && !matches!(text.as_str(), "nil" | "true" | "false")
        && Symbol::parse(&text) == *symbol
    {
        Ok(text)
    } else {
        Err(Error::new(format!("Symbol {text:?} cannot be printed readably")))
    }
}
fn keyword_text(keyword: &Keyword, valid_name: fn(&str) -> bool) -> Result<String, Error> {
    let text = qualified(&keyword.namespace, &keyword.name);
    let token = format!(":{text}");
    // Keyword bodies may start with a digit, as `:1` reads.
    let body_ok = !text.is_empty()
        && !text.chars().any(forms::delimiter)
        && !text.starts_with(':')
        && valid_name(&token);
    if body_ok && Keyword::parse(&text) == *keyword {
        Ok(token)
    } else {
        Err(Error::new(format!("Keyword {text:?} cannot be printed readably")))
    }
}
fn tag_text(tag: &Symbol, value: &Value, valid_name: fn(&str) -> bool) -> Result<String, Error> {
    let text = symbol_text(tag, valid_name)?;
    if !text.starts_with(char::is_alphabetic) {
        return Err(Error::new(format!("Tag {text:?} must start with a letter")));
    }
    // The built-in tag reads only a vector back.
    if text == "queue" && !matches!(value.unmeta(), Value::Vector(_)) {
        return Err(Error::new("Queue literal expects a vector for its elements."));
    }
    Ok(text)
}

// ---------------------------------------------------------------------------
// Reading

/// A reader for one tag: its value in, the tagged value out.
pub type TagReader = dyn Fn(Value) -> Result<Value, String>;
/// The fallback for tags with no reader, as `clojure.edn`'s `:default`.
pub type DefaultReader = dyn Fn(&Symbol, Value) -> Result<Value, String>;

/// Reading options, following `clojure.edn`'s `:readers` and `:default`.
pub struct Options {
    /// Reader work units: one per source byte, form and byte of expanded key namespace.
    pub work_allowance: u64,
    /// Deepest collection, tag or metadata nesting accepted.
    pub max_depth: usize,
    /// Readers for tags, taking precedence over the built-in tags.
    pub readers: HashMap<Symbol, Box<TagReader>>,
    /// The reader for any other tag. Without one, other tags are an error.
    pub default: Option<Box<DefaultReader>>,
}
impl Default for Options {
    fn default() -> Self {
        Options {
            work_allowance: forms::DEFAULT_WORK_ALLOWANCE,
            max_depth: 1024,
            readers: HashMap::new(),
            default: None,
        }
    }
}
impl Options {
    /// Options that keep every unknown tag as [`Value::Tagged`].
    pub fn preserving_tags() -> Self {
        Options {
            default: Some(Box::new(|tag, value| Ok(Value::Tagged(tag.clone(), Box::new(value))))),
            ..Options::default()
        }
    }
}
