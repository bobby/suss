//! What to write instead of a Clojure name that Suss leaves out.
use suss_reader::Symbol;

/// The end of the error about an unresolved name.
pub(super) fn advice(symbol: &Symbol) -> String {
    if let Some(class) = &symbol.namespace { return static_member(class, &symbol.name); }
    match symbol.name.as_str() {
        "time" => ". Suss leaves out time because a program has no clock of its own. To measure a call, see https://bobby.github.io/suss/core-migration.html".into(),
        "locking" => ". Suss leaves out locking because it has no threads. Use swap! to update shared state".into(),
        name => {
            let (package, class) = name.rsplit_once('.').unwrap_or(("", name));
            if !class.starts_with(char::is_uppercase) { return String::new(); }
            // The names of java.lang need no package.
            let known = package.is_empty() && instead_of("java.lang", class) != (None, None);
            let package = if known { "java.lang" } else { package };
            let jvm = package == "clojure.lang" || package.starts_with("java.") || package.starts_with("javax.");
            if (jvm || package.is_empty()) && (class.ends_with("Exception") || class.ends_with("Error") || class == "Throwable") {
                return ". Suss has no JVM exception classes. Use Exception, or ExceptionInfo for ex-info".into();
            }
            if !jvm { return String::new(); }
            let instead = match instead_of(package, class) {
                (Some(test), Some(target)) => format!("Use {test} to test a value, or {target} to extend a protocol"),
                (Some(test), None) => format!("Use {test} to test a value"),
                (None, Some(target)) => format!("Use {target}"),
                (None, None) => "A .cljc file can have a :suss reader branch that does without them".into(),
            };
            format!(". Suss has no JVM class names. {instead}")
        }
    }
}

/// The predicate for the values of a class, and the types to extend a protocol to.
fn instead_of(package: &str, class: &str) -> (Option<&'static str>, Option<&'static str>) {
    match (package, class) {
        ("clojure.lang", class) => match class {
            "Keyword" => (Some("keyword?"), Some("Keyword")),
            "Symbol" => (Some("symbol?"), Some("Symbol")),
            "Named" => (Some("ident?"), Some("Keyword and Symbol")),
            "IPersistentVector" | "APersistentVector" | "PersistentVector" => (Some("vector?"), Some("PersistentVector, Subvec and MapEntry")),
            "IPersistentMap" | "APersistentMap" => (Some("map?"), Some("PersistentArrayMap, PersistentHashMap and PersistentTreeMap")),
            "PersistentArrayMap" => (Some("map?"), Some("PersistentArrayMap")),
            "PersistentHashMap" => (Some("map?"), Some("PersistentHashMap")),
            "PersistentTreeMap" => (Some("map?"), Some("PersistentTreeMap")),
            "MapEntry" => (Some("map-entry?"), Some("MapEntry")),
            "PersistentQueue" => (None, Some("PersistentQueue")),
            "IPersistentSet" | "APersistentSet" => (Some("set?"), Some("PersistentHashSet and PersistentTreeSet")),
            "PersistentHashSet" => (Some("set?"), Some("PersistentHashSet")),
            "PersistentTreeSet" => (Some("set?"), Some("PersistentTreeSet")),
            "IPersistentList" | "PersistentList" => (Some("list?"), Some("List and EmptyList")),
            "LazySeq" => (Some("seq?"), Some("LazySeq")),
            "ISeq" | "ASeq" => (Some("seq?"), None),
            "Seqable" => (Some("seqable?"), None),
            "IPersistentCollection" => (Some("coll?"), None),
            "Sequential" => (Some("sequential?"), None),
            "Associative" => (Some("associative?"), None),
            "Counted" => (Some("counted?"), None),
            "Indexed" => (Some("indexed?"), None),
            "IRecord" => (Some("record?"), None),
            "IFn" => (Some("ifn?"), None),
            "Fn" | "AFn" | "AFunction" => (Some("fn?"), Some("function")),
            "Var" => (Some("var?"), Some("Var")),
            "Atom" => (None, Some("Atom")),
            "Volatile" => (Some("volatile?"), Some("Volatile")),
            "Delay" => (Some("delay?"), Some("Delay")),
            "Reduced" => (Some("reduced?"), None),
            "ExceptionInfo" | "IExceptionInfo" => (None, Some("ExceptionInfo")),
            _ => (None, None),
        },
        ("java.lang", "CharSequence") => (Some("string?"), Some("string")),
        ("java.lang", "Character") => (Some("char?"), None),
        ("java.lang", "Integer" | "Short" | "Byte") => (Some("int?"), Some("java.lang.Long")),
        ("java.lang", "Float") => (Some("float?"), Some("java.lang.Double")),
        ("java.lang", "Object") => (Some("some?"), Some("default")),
        ("java.util", "UUID") => (Some("uuid?"), Some("UUID")),
        ("java.util", "Date") => (Some("inst?"), None),
        _ => (None, None),
    }
}

/// What to write instead of a static member of a common JVM class.
fn static_member(class: &str, member: &str) -> String {
    let full = class;
    if member.starts_with('.') && member.len() > 1 && class.starts_with(char::is_uppercase) {
        return ". Suss has no method values. Write a function that calls the method".into();
    }
    let class = full.strip_prefix("java.lang.").or_else(|| full.strip_prefix("java.util.")).unwrap_or(full);
    let instead = match (class, member) {
        ("Math" | "StrictMath", "abs" | "max" | "min") => member,
        ("Math" | "StrictMath", _) => return math(member).map_or_else(
            || ". Suss has no JVM static members. Mathematical functions are in clojure.math".into(),
            |name| format!(". Suss has no JVM static members. Use {}", qualified(&format!("clojure.math/{name}")))),
        ("Long" | "Integer" | "Short" | "Byte", "parseLong" | "parseInt" | "parseShort" | "parseByte") => "parse-long, which reads decimal digits",
        ("Double" | "Float", "parseDouble" | "parseFloat") => "parse-double",
        ("Boolean", "parseBoolean") => "parse-boolean",
        ("Double" | "Float", "isNaN") => "NaN?",
        ("Double" | "Float", "isInfinite") => "infinite?",
        ("Double" | "Float", "NaN") => "##NaN",
        ("Double" | "Float", "POSITIVE_INFINITY") => "##Inf",
        ("Double" | "Float", "NEGATIVE_INFINITY") => "##-Inf",
        ("Long", "MAX_VALUE") => "9223372036854775807",
        ("Long", "MIN_VALUE") => "-9223372036854775808",
        ("Integer", "MAX_VALUE") => "2147483647",
        ("Integer", "MIN_VALUE") => "-2147483648",
        ("String", "valueOf") => "str",
        ("String", "format") => "format",
        ("String", "join") => "clojure.string/join",
        ("UUID", "randomUUID") => "random-uuid",
        ("UUID", "fromString") => "parse-uuid",
        ("System", "currentTimeMillis" | "nanoTime") => return ". Suss has no JVM static members, and a program has no clock of its own. See https://bobby.github.io/suss/core-migration.html".into(),
        ("Thread" | "System" | "Character" | "Integer" | "Long" | "Short" | "Byte" | "Double" | "Float" | "Boolean" | "String" | "UUID" | "Arrays" | "Collections" | "Objects", _) =>
            return ". Suss has no JVM static members".into(),
        _ if full.starts_with("java.") || full.starts_with("javax.") || full.starts_with("clojure.lang.") => return ". Suss has no JVM static members".into(),
        _ => return String::new(),
    };
    format!(". Suss has no JVM static members. Use {}", qualified(instead))
}

/// A function, and the namespace to require for it.
fn qualified(function: &str) -> String {
    match function.split_once('/').filter(|(namespace, _)| !namespace.is_empty()) {
        Some((namespace, _)) => format!("{function} (require {namespace})"),
        None => function.into(),
    }
}

/// The function or constant of clojure.math that wraps a member of `Math`.
fn math(member: &str) -> Option<String> {
    const NAMES: &[&str] = &[
        "E", "PI", "IEEE-remainder", "acos", "add-exact", "asin", "atan", "atan2", "cbrt", "ceil", "copy-sign", "cos",
        "cosh", "decrement-exact", "exp", "expm1", "floor", "floor-div", "floor-mod", "get-exponent", "hypot",
        "increment-exact", "log", "log10", "log1p", "multiply-exact", "negate-exact", "next-after", "next-down", "next-up",
        "pow", "random", "rint", "round", "scalb", "signum", "sin", "sinh", "sqrt", "subtract-exact", "tan", "tanh",
        "to-degrees", "to-radians", "ulp",
    ];
    NAMES.iter().find(|name| name.replace('-', "").eq_ignore_ascii_case(member)).map(|name| (*name).to_owned())
}

/// The values that a common method of a JVM class belongs to, and the function
/// to use instead. Core's `check-jvm-method` knows the names of the values.
pub(in crate::portable) fn method(name: &str) -> Option<(&'static str, String)> {
    let (receiver, function) = match name {
        "toString" => ("any", "str"),
        "equals" => ("any", "="),
        "indexOf" => ("string", "clojure.string/index-of"),
        "lastIndexOf" => ("string", "clojure.string/last-index-of"),
        "toLowerCase" => ("string", "clojure.string/lower-case"),
        "startsWith" => ("string", "clojure.string/starts-with?"),
        "endsWith" => ("string", "clojure.string/ends-with?"),
        "contains" => ("string", "clojure.string/includes?"),
        "trim" | "strip" => ("string", "clojure.string/trim"),
        "isBlank" => ("string", "clojure.string/blank?"),
        "replace" | "replaceAll" => ("string", "clojure.string/replace"),
        "replaceFirst" => ("string", "clojure.string/replace-first"),
        "split" => ("string", "clojure.string/split"),
        "substring" | "subSequence" => ("string", "subs"),
        "isEmpty" => ("string", "empty?"),
        "concat" => ("string", "str"),
        "matches" => ("string", "re-matches"),
        "compareTo" => ("string", "compare"),
        "getMessage" => ("error", "ex-message"),
        "getCause" => ("error", "ex-cause"),
        "getData" => ("error", "ex-data"),
        _ => return None,
    };
    Some((receiver, qualified(function)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_members_name_an_alternative() {
        for (class, member, instead) in [
            ("Math", "sqrt", "Use clojure.math/sqrt"), ("Math", "floorMod", "Use clojure.math/floor-mod"),
            ("java.lang.Math", "IEEEremainder", "Use clojure.math/IEEE-remainder"), ("Math", "abs", "Use abs"),
            ("Math", "fma", "are in clojure.math"), ("java.util.UUID", "randomUUID", "Use random-uuid"),
            ("java.util.Base64", "getEncoder", "no JVM static members"), ("Integer", "parseInt", "Use parse-long"), ("String", ".length", "no method values"),
            ("Integer", "toString", "no JVM static members"),
        ] {
            let advice = advice(&Symbol::namespaced(class, member));
            assert!(advice.contains(instead), "{class}/{member}: {advice}");
        }
        assert_eq!(advice(&Symbol::namespaced("my.app", "sqrt")), "");
        assert_eq!(advice(&Symbol::namespaced("m", "sqrt")), "");
    }

    #[test]
    fn only_class_names_get_advice_about_classes() {
        for name in ["clojure.lang.Keyword", "java.util.List", "javax.crypto.Cipher", "CharSequence", "Integer"] {
            assert!(advice(&Symbol::new(name)).contains("no JVM class names"), "{name}");
        }
        for name in ["Keyword", "my.app.Point", "clojure.lang", "java.util", "javascript.Thing", "clojure.lang.x", "my.app.ParseError", "Point"] {
            assert_eq!(advice(&Symbol::new(name)), "", "{name}");
        }
        for name in ["IOException", "java.io.IOException", "java.lang.Throwable"] {
            assert!(advice(&Symbol::new(name)).contains("no JVM exception classes"), "{name}");
        }
    }
}
