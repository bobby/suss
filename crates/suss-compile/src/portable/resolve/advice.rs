//! What to write instead of a Clojure name that Suss leaves out.
use suss_reader::Symbol;

/// The end of the error about an unresolved name.
pub(super) fn advice(symbol: &Symbol) -> String {
    if symbol.namespace.is_some() { return String::new(); }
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

#[cfg(test)]
mod tests {
    use super::*;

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
