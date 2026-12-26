use super::{Observation, Value, json};

pub(super) fn tagged(value: &Observation) -> Value {
    let units = |units: &[u16]| json!({"tag": "string", "units": units});
    match value {
        Observation::Nil => json!({"tag": "nil"}),
        Observation::Bool(value) => json!({"tag": "bool", "value": value}),
        Observation::Number(bits) => json!({"tag": "f64", "bits": format!("{bits:016x}")}),
        Observation::Long(value) => json!({"tag":"long", "value":value.to_string()}),
        Observation::Uuid { most, least } => {
            json!({"tag":"uuid", "most":most.to_string(), "least":least.to_string()})
        }
        Observation::BigInt(value) => json!({"tag":"bigint", "value":value}),
        Observation::Decimal { unscaled, scale } => {
            json!({"tag":"decimal", "unscaled":unscaled, "scale":scale})
        }
        Observation::Ratio(numerator, denominator) => {
            json!({"tag":"ratio", "numerator":numerator, "denominator":denominator})
        }
        Observation::String(value) => units(value),
        Observation::Keyword(namespace, name) | Observation::Symbol(namespace, name) => {
            let tag = if matches!(value, Observation::Keyword(..)) {
                "keyword"
            } else {
                "symbol"
            };
            json!({"tag": tag, "namespace": namespace.as_ref().map(|value| units(value))
                .unwrap_or(json!({"tag": "nil"})), "name": units(name)})
        }
        Observation::Vector(items) | Observation::List(items) | Observation::Set(items) => {
            let tag = match value {
                Observation::Vector(_) => "vector",
                Observation::List(_) => "seq",
                _ => "set",
            };
            json!({"tag": tag, "items": items.iter().map(tagged).collect::<Vec<_>>()})
        }
        Observation::Map(entries) => json!({"tag": "map", "entries": entries.iter()
            .map(|(key, value)| vec![tagged(key), tagged(value)])
            .collect::<Vec<_>>()}),
        Observation::Record(name, entries) => {
            json!({"tag": "record", "type": name, "entries": entries.iter()
            .map(|(key, value)| vec![tagged(key), tagged(value)])
            .collect::<Vec<_>>()})
        }
        Observation::ExceptionInfo {
            message,
            data,
            cause,
        } => json!({
            "tag": "exception-info", "message": tagged(message),
            "data": tagged(data), "cause": tagged(cause),
        }),
    }
}

pub(super) fn text(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// Harness keywords and symbols, as written (`p/thrown?` keeps its alias).
pub(super) fn name(value: &Observation) -> Option<String> {
    match value {
        Observation::Keyword(namespace, name) | Observation::Symbol(namespace, name) => {
            Some(match namespace {
                Some(namespace) => format!("{}/{}", text(namespace), text(name)),
                None => text(name),
            })
        }
        _ => None,
    }
}

pub(super) fn items(value: Observation) -> Option<Vec<Observation>> {
    match value {
        Observation::Vector(items) | Observation::List(items) => Some(items),
        _ => None,
    }
}

pub(super) fn count(value: &Observation) -> Option<usize> {
    match value {
        Observation::Long(value) => usize::try_from(*value).ok(),
        _ => None,
    }
}
