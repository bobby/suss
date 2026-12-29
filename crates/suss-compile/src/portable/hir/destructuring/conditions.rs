//! Clojure's `:pre` and `:post` conditions, as `clojure.core/fn` expands them
//! before it destructures the parameters.
use super::*;

/// The conditions under `:pre` or `:post`, in the order Clojure asserts them.
fn conditions(value: Option<&Form>, name: &str) -> Result<Vec<Form>, Diagnostic> {
    match value.map(|form| (&form.kind, form)) {
        None | Some((Kind::Nil, _)) => Ok(Vec::new()),
        Some((Kind::Vector(items) | Kind::List(items) | Kind::Set(items), _)) => Ok(items.clone()),
        Some((_, form)) => Err(fail(
            form.span.clone(),
            format!("Function :{name} requires a collection of conditions"),
        )),
    }
}
fn entry<'a>(entries: &'a [Form], name: &str) -> Option<&'a Form> {
    entries.chunks_exact(2).find(|pair| keyword(&pair[0], name)).map(|pair| &pair[1])
}
/// A key of the parameter vector's metadata. The outermost prefix wins. A
/// keyword prefix is its own value here: it is no collection either.
fn metadata_entry<'a>(metadata: &'a [Form], name: &str) -> Option<&'a Form> {
    metadata.iter().find_map(|prefix| match &prefix.kind {
        Kind::Keyword(_) if keyword(prefix, name) => Some(prefix),
        Kind::Map(entries) => entry(entries, name),
        _ => None,
    })
}
/// The parameter metadata without its conditions, which are now in the body.
fn without_conditions(metadata: &[Form]) -> Vec<Form> {
    let condition = |form: &Form| keyword(form, "pre") || keyword(form, "post");
    metadata.iter().filter(|prefix| !condition(prefix)).map(|prefix| {
        let mut prefix = prefix.clone();
        if let Kind::Map(entries) = &mut prefix.kind {
            *entries = entries.chunks_exact(2).filter(|pair| !condition(&pair[0]))
                .flatten().cloned().collect();
        }
        prefix
    }).collect()
}

/// Expand a method's conditions into its body. A map followed by more body
/// forms is the condition map; one that is the whole body is the result.
/// Expanding the returned method again changes nothing.
pub(super) fn expand(args: &[Form]) -> Result<Vec<Form>, Diagnostic> {
    let Some((params, body)) = args.split_first() else { return Ok(Vec::new()) };
    let (pre, post, body, condition_map) = match body {
        [Form { kind: Kind::Map(entries), .. }, rest @ ..] if !rest.is_empty() =>
            (entry(entries, "pre"), entry(entries, "post"), rest, true),
        _ => (metadata_entry(&params.metadata, "pre"), metadata_entry(&params.metadata, "post"), body, false),
    };
    let assertion = |condition: Form| call(&condition.clone(), "clojure.core/assert", vec![condition]);
    let pre = conditions(pre, "pre")?;
    let post_present = post.is_some_and(|form| !matches!(form.kind, Kind::Nil));
    let post = conditions(post, "post")?;
    let mut params = params.clone();
    params.metadata = without_conditions(&params.metadata);
    let mut result = vec![params];
    result.extend(pre.into_iter().map(assertion));
    if post_present {
        let owner = &args[0];
        let value = call(owner, "do", body.to_vec());
        let binding = make(owner, Kind::Vector(vec![symbol(owner, "%"), value]));
        let mut checked = vec![binding];
        checked.extend(post.into_iter().map(assertion));
        checked.push(symbol(owner, "%"));
        result.push(call(owner, "let*", checked));
    } else {
        // The next body form can itself be a map, which is only a value.
        if condition_map && result.len() == 1 && body.len() > 1 && matches!(body[0].kind, Kind::Map(_)) {
            result.push(make(&body[0], Kind::Nil));
        }
        result.extend_from_slice(body);
    }
    Ok(result)
}
