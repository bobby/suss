//! Rebuild source forms from analyzer EDN.
use super::*;

fn list(items: Vec<Form>) -> Form {
    Form { span: 0..0, metadata: Vec::new(), kind: Kind::List(items) }
}
fn symbol_form(name: &str) -> Form {
    Form { span: 0..0, metadata: Vec::new(), kind: Kind::Symbol(Symbol::new(name)) }
}
fn op(node: &Value) -> Result<&Keyword, String> {
    match field(node, "op")? {
        Value::Keyword(k) => Ok(k),
        _ => Err("Node's op is not a keyword".into()),
    }
}

/// The form a node was analyzed from, rebuilt from its children, as
/// tools.analyzer's `emit-form`. Analyzing it again in the same environment
/// gives an equal node, apart from source positions and generated names.
pub fn emit_form(node: &Value) -> Result<Form, String> {
    stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || emit_inner(node))
}

/// The forms of a body: a `do` the analyzer made for a body contributes its
/// forms, not itself.
fn body_forms(node: &Value) -> Result<Vec<Form>, String> {
    if get(node, "body?") == Some(&Value::Bool(true)) && op(node)?.name == "do" {
        let mut forms = items(node, "statements")?.iter().map(emit_form).collect::<Result<Vec<_>, _>>()?;
        forms.push(emit_form(field(node, "ret")?)?);
        Ok(forms)
    } else {
        Ok(vec![emit_form(node)?])
    }
}

fn binding_name(binding: &Value) -> Result<Form, String> {
    Ok(value_to_form(field(binding, "form")?))
}

/// A macro-phase definition of a function whose methods all take `&form`
/// and `&env` first, as `defmacro` makes.
fn is_macro_definition(node: &Value) -> bool {
    let phase = get(node, "env").and_then(|env| get(env, "phase"));
    let Some(init) = get(node, "init") else { return false };
    phase == Some(&kw("macro"))
        && get(init, "op") == Some(&kw("fn"))
        && items(init, "methods").is_ok_and(|methods| {
            methods.iter().all(|method| {
                items(method, "params").is_ok_and(|params| {
                    params.len() >= 2
                        && get(&params[0], "name") == Some(&sym(None, "&form"))
                        && get(&params[1], "name") == Some(&sym(None, "&env"))
                })
            })
        })
}

fn emit_inner(node: &Value) -> Result<Form, String> {
    let op = op(node)?;
    let emitted = |key: &str| emit_form(field(node, key)?);
    let all = |key: &str| items(node, key)?.iter().map(emit_form).collect::<Result<Vec<_>, _>>();
    let head = |name: &str, rest: Vec<Form>| {
        let mut forms = vec![symbol_form(name)];
        forms.extend(rest);
        list(forms)
    };
    let collection = |kind: fn(Vec<Form>) -> Kind, forms: Vec<Form>| Form { span: 0..0, metadata: Vec::new(), kind: kind(forms) };
    Ok(match (op.namespace.as_deref(), op.name.as_str()) {
        (None, "const") => value_to_form(field(node, "val")?),
        (None, "quote") => head("quote", vec![value_to_form(field(field(node, "expr")?, "val")?)]),
        (None, "vector") => collection(Kind::Vector, all("items")?),
        (None, "set") => collection(Kind::Set, all("items")?),
        (None, "map") => {
            let keys = all("keys")?;
            let vals = all("vals")?;
            collection(Kind::Map, keys.into_iter().zip(vals).flat_map(|(k, v)| [k, v]).collect())
        }
        (None, "with-meta") => {
            let mut form = emitted("expr")?;
            form.metadata = vec![emitted("meta")?];
            form
        }
        (None, "local") | (None, "binding") => match field(node, "name")? {
            Value::Symbol(s) => symbol_form(&s.name),
            _ => return Err("Local without a name".into()),
        },
        (None, "var") | (None, "js-var") => value_to_form(field(node, "var")?),
        (None, "do") => {
            let mut forms = all("statements")?;
            forms.push(emitted("ret")?);
            head("do", forms)
        }
        (None, "if") => head("if", vec![emitted("test")?, emitted("then")?, emitted("else")?]),
        (None, "let") | (None, "loop") | (None, "letfn") => {
            let mut bindings = Vec::new();
            for binding in items(node, "bindings")? {
                bindings.push(binding_name(binding)?);
                bindings.push(emit_form(field(binding, "init")?)?);
            }
            let mut forms = vec![collection(Kind::Vector, bindings)];
            forms.extend(body_forms(field(node, "body")?)?);
            head(match op.name.as_str() { "let" => "let*", "letfn" => "letfn*", _ => "loop*" }, forms)
        }
        (None, "recur") => head("recur", all("exprs")?),
        (None, "fn") => {
            let mut forms = Vec::new();
            if let Some(local) = get(node, "local") {
                forms.push(binding_name(local)?);
            }
            for method in items(node, "methods")? {
                let params = items(method, "params")?;
                let mut names = params.iter().map(binding_name).collect::<Result<Vec<_>, _>>()?;
                if get(method, "variadic?") == Some(&Value::Bool(true)) && !names.is_empty() {
                    names.insert(names.len() - 1, symbol_form("&"));
                }
                let mut clause = vec![collection(Kind::Vector, names)];
                clause.extend(body_forms(field(method, "body")?)?);
                forms.push(list(clause));
            }
            head("fn*", forms)
        }
        (None, "def") if is_macro_definition(node) => {
            // defmacro: the macro session defines a function of &form, &env
            // and the macro's own parameters.
            let Value::Symbol(name) = field(node, "name")? else { return Err("def without a name".into()) };
            let mut name = symbol_form(&name.name);
            if let Some(meta) = get(node, "meta") {
                // defmacro itself restores the compiler-owned macro flag.
                // Keep semantic AST/Var metadata intact, while emitting only
                // the remaining declaration attributes in the source name.
                let mut meta = meta.clone();
                if let Value::Map(entries) = &mut meta {
                    entries.remove(&kw("macro"));
                }
                if !matches!(&meta, Value::Map(entries) if entries.is_empty()) {
                    name.metadata = vec![value_to_form(&meta)];
                }
            }
            let mut forms = vec![name];
            if let Some(doc) = get(node, "doc") {
                forms.push(value_to_form(doc));
            }
            for method in items(field(node, "init")?, "methods")? {
                let params = &items(method, "params")?[2..];
                let mut names = params.iter().map(binding_name).collect::<Result<Vec<_>, _>>()?;
                if get(method, "variadic?") == Some(&Value::Bool(true)) && !names.is_empty() {
                    names.insert(names.len() - 1, symbol_form("&"));
                }
                let mut clause = vec![collection(Kind::Vector, names)];
                clause.extend(body_forms(field(method, "body")?)?);
                forms.push(list(clause));
            }
            let mut form = list(forms);
            if let Kind::List(items) = &mut form.kind {
                items.insert(0, value_to_form(&sym(Some("suss.core"), "defmacro")));
            }
            form
        }
        (None, "def") => {
            let Value::Symbol(name) = field(node, "name")? else { return Err("def without a name".into()) };
            let mut name = symbol_form(&name.name);
            if let Some(meta) = get(node, "meta") {
                name.metadata = vec![value_to_form(meta)];
            }
            let mut forms = vec![name];
            if let Some(doc) = get(node, "doc") {
                forms.push(value_to_form(doc));
            }
            if let Some(init) = get(node, "init") {
                forms.push(emit_form(init)?);
            }
            let once = get(node, "suss/once") == Some(&Value::Bool(true));
            let mut form = head("def", forms);
            if once && let Kind::List(items) = &mut form.kind {
                items[0] = value_to_form(&sym(Some("suss.core"), "defonce"));
            }
            form
        }
        (None, "set!") => head("set!", vec![emitted("target")?, emitted("val")?]),
        (None, "invoke") => {
            let mut forms = vec![emitted("fn")?];
            forms.extend(all("args")?);
            list(forms)
        }
        (None, "new") => {
            let mut forms = vec![emitted("class")?];
            forms.extend(all("args")?);
            head("new", forms)
        }
        (None, "throw") => head("throw", vec![emitted("exception")?]),
        (None, "try") => {
            let mut forms = body_forms(field(node, "body")?)?;
            for catch in items(node, "catches")? {
                let mut clause = vec![
                    symbol_form("catch"),
                    value_to_form(field(field(catch, "class")?, "val")?),
                    binding_name(field(catch, "local")?)?,
                ];
                clause.extend(body_forms(field(catch, "body")?)?);
                forms.push(list(clause));
            }
            if let Some(cleanup) = get(node, "finally") {
                let mut clause = vec![symbol_form("finally")];
                clause.extend(body_forms(cleanup)?);
                forms.push(list(clause));
            }
            head("try", forms)
        }
        (Some("suss"), "this-as") => {
            let mut forms = vec![symbol_form("this-as"), binding_name(field(node, "local")?)?];
            forms.extend(body_forms(field(node, "body")?)?);
            list(forms)
        }
        (Some("suss"), "future") => {
            let mut forms = vec![value_to_form(&sym(Some("suss.async"), "future*"))];
            forms.extend(body_forms(field(node, "body")?)?);
            list(forms)
        }
        (Some("suss"), "await") => list(vec![value_to_form(&sym(Some("suss.async"), "await*")), emitted("value")?]),
        (Some("suss"), "intrinsic") => emit_intrinsic(node)?,
        (Some("suss"), "ns") => value_to_form(field(node, "form")?),
        _ => return Err(format!("Cannot emit a form for op {op:?}")),
    })
}

/// An intrinsic's form with each of its argument nodes emitted in place of
/// the operand it was analyzed from, so edits to them apply, and map and set
/// literals that are arguments keep their order. An operand matches the first
/// unused argument whose `:form` equals it; operands that match none are
/// emitted as written.
fn emit_intrinsic(node: &Value) -> Result<Form, String> {
    let form = field(node, "form")?;
    let args = items(node, "args")?;
    let mut by_form: BTreeMap<&Value, Vec<usize>> = BTreeMap::new();
    for (index, arg) in args.iter().enumerate().rev() {
        if let Some(form) = get(arg, "form") {
            by_form.entry(form).or_default().push(index);
        }
    }
    fn rebuild(value: &Value, root: bool, args: &[Value], by_form: &mut BTreeMap<&Value, Vec<usize>>) -> Result<Form, String> {
        stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, || {
            let metadata = match value {
                Value::Meta(_, meta) => vec![value_to_form(&Value::Map(meta.clone()))],
                _ => Vec::new(),
            };
            if !root && let Some(index) = by_form.get_mut(value).and_then(Vec::pop) {
                let mut emitted = emit_form(&args[index])?;
                // A collection's semantic metadata has its own with-meta
                // node. Reattaching its :form positions as written metadata
                // would introduce a new with-meta node on the next analysis.
                if emitted.metadata.is_empty()
                    && !matches!(emitted.kind, Kind::Vector(_) | Kind::Map(_) | Kind::Set(_))
                {
                    emitted.metadata = metadata;
                }
                return Ok(emitted);
            }
            let children = |items: &[Value], by_form: &mut BTreeMap<&Value, Vec<usize>>| {
                items.iter().map(|item| rebuild(item, false, args, by_form)).collect::<Result<Vec<_>, String>>()
            };
            let kind = match value.unmeta() {
                Value::List(items) => Kind::List(children(items, by_form)?),
                Value::Vector(items) => Kind::Vector(children(items, by_form)?),
                Value::Set(items) => Kind::Set(children(&items.iter().cloned().collect::<Vec<_>>(), by_form)?),
                Value::Map(map) => {
                    let mut entries = Vec::new();
                    for (k, v) in map {
                        entries.push(rebuild(k, false, args, by_form)?);
                        entries.push(rebuild(v, false, args, by_form)?);
                    }
                    Kind::Map(entries)
                }
                _ => return Ok(value_to_form(value)),
            };
            Ok(Form { span: 0..0, metadata, kind })
        })
    }
    rebuild(form, true, args, &mut by_form)
}
