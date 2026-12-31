//! Source namespace directives against an explicit declaration catalog.
//! This is not a file loader or a compiled macro-session implementation.
use super::{
    Diagnostic,
    resolve::{Environment, Phase},
};
use suss_reader::forms::{Form, Kind};

/// Resolve `::name` in the current namespace and `::alias/name` through its
/// aliases, as Clojure's reader does when it reads each top-level form. An
/// unknown alias is Clojure's "Invalid token" error (#30).
pub(crate) fn resolve_auto_keywords(
    forms: &mut [Form],
    env: &Environment,
    phase: Phase,
) -> Result<(), Diagnostic> {
    let current = env.current_namespace(phase);
    let mut pending = forms.iter_mut().collect::<Vec<_>>();
    while let Some(form) = pending.pop() {
        let Form { span, metadata, kind } = form;
        pending.extend(metadata.iter_mut());
        match kind {
            Kind::AutoKeyword(keyword) => {
                let namespace = match &keyword.namespace {
                    None => current,
                    Some(alias) => env.aliased_namespace(phase, alias).ok_or_else(|| Diagnostic {
                        span: span.clone(),
                        message: format!("Invalid token: ::{alias}/{}", keyword.name),
                    })?,
                };
                *kind = Kind::Keyword(suss_reader::Keyword {
                    namespace: Some(namespace.into()),
                    name: std::mem::take(&mut keyword.name),
                });
            }
            Kind::Symbol(symbol) => {
                // A symbol key of `#::{…}` or `#::alias{…}`.
                let Some(alias) = suss_reader::forms::auto_symbol_alias(symbol) else { continue };
                let namespace = if alias.is_empty() { current } else {
                    env.aliased_namespace(phase, alias).ok_or_else(|| Diagnostic {
                        span: span.clone(),
                        message: format!("Unknown auto-resolved namespace alias: {alias}"),
                    })?
                };
                symbol.namespace = Some(namespace.into());
            }
            Kind::List(items)
            | Kind::Vector(items)
            | Kind::Set(items)
            | Kind::Map(items)
            | Kind::Conditional(items)
            | Kind::SplicingConditional(items) => pending.extend(items.iter_mut()),
            Kind::Discard(target) | Kind::Tagged { form: target, .. } => pending.push(target),
            Kind::Prefix { operator, target } => {
                pending.push(operator);
                pending.push(target);
            }
            Kind::NativeConstant { .. }
            | Kind::Nil
            | Kind::Bool(_)
            | Kind::Number(_)
            | Kind::Long(_)
            | Kind::Instant(_) | Kind::Uuid(_)
                | Kind::Pattern(_)
                | Kind::Exact(_)
            | Kind::String(_)
            | Kind::Keyword(_) => {}
        }
    }
    Ok(())
}

fn error(form: &Form, message: &str) -> Diagnostic {
    Diagnostic {
        span: form.span.clone(),
        message: message.into(),
    }
}
fn located<T>(result: Result<T, Diagnostic>, form: &Form) -> Result<T, Diagnostic> {
    result.map_err(|mut error| {
        error.span = form.span.clone();
        error
    })
}
fn symbol(form: &Form) -> Result<&str, Diagnostic> {
    match &form.kind {
        Kind::Symbol(value) if value.namespace.is_none() => Ok(&value.name),
        _ => Err(error(form, "Expected unqualified symbol")),
    }
}
fn keyword(form: &Form) -> Result<&str, Diagnostic> {
    match &form.kind {
        Kind::Keyword(value) if value.namespace.is_none() => Ok(&value.name),
        _ => Err(error(form, "Expected unqualified namespace option keyword")),
    }
}
fn sequence(form: &Form) -> Result<&[Form], Diagnostic> {
    match &form.kind {
        Kind::List(items) | Kind::Vector(items) => Ok(items),
        _ => Err(error(form, "Expected namespace symbol sequence")),
    }
}
fn renames(form: &Form) -> Result<Vec<(&Form, &Form)>, Diagnostic> {
    let Kind::Map(items) = &form.kind else {
        return Err(error(form, "Namespace renames must be a map"));
    };
    if items.len() % 2 != 0 {
        return Err(error(form, "Namespace rename has no target"));
    }
    let mut names = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for pair in items.chunks_exact(2) {
        if !names.insert(symbol(&pair[0])?) {
            return Err(error(&pair[0], "Duplicate namespace rename"));
        }
        symbol(&pair[1])?;
        out.push((&pair[0], &pair[1]));
    }
    Ok(out)
}
fn requirement<'a>(spec: &'a Form, clause: &str) -> Result<Requirement<'a>, Diagnostic> {
    // Prefixes are stored outermost first. The pinned reader merges outer
    // metadata over the already read inner metadata, so only the first effective
    // reload key is interpreted; shadowed values are not directives.
    let effective = spec.metadata.iter().find_map(|metadata| {
        let key = |form: &Form| matches!(&form.kind, Kind::Keyword(key) if key.namespace.is_none() && key.name == "reload");
        if key(metadata) {
            Some(None)
        } else if let Kind::Map(entries) = &metadata.kind {
            entries.chunks_exact(2).rev().find(|entry| key(&entry[0])).map(|entry| Some(&entry[1]))
        } else {
            None
        }
    });
    let use_clause = matches!(clause, "use" | "use-macros");
    let reload = if let Some(value) = effective {
        if !matches!(clause, "require-macros" | "use-macros") {
            return Err(error(
                spec,
                "Require reload metadata needs source loading and initialization policy, not yet integrated",
            ));
        }
        match value.map(|form| &form.kind) {
            Some(Kind::Nil | Kind::Bool(false)) => super::MacroReload::Once,
            Some(Kind::Keyword(key)) if key.namespace.is_none() && key.name == "reload" => {
                super::MacroReload::Reload
            }
            Some(Kind::Keyword(key)) if key.namespace.is_none() && key.name == "reload-all" => {
                super::MacroReload::ReloadAll
            }
            _ => {
                return Err(error(
                    spec,
                    "Macro reload metadata must be :reload, :reload-all, nil or false",
                ));
            }
        }
    } else {
        super::MacroReload::Once
    };
    let items = match &spec.kind {
        Kind::Symbol(_) => std::slice::from_ref(spec),
        Kind::Vector(items) | Kind::List(items) if !items.is_empty() => items,
        _ => return Err(error(spec, "Require expects a namespace symbol or libspec")),
    };
    symbol(&items[0])?;
    if items.len() % 2 == 0 {
        return Err(error(spec, "Require option has no value"));
    }
    let mut options = std::collections::BTreeSet::new();
    let mut alias = None;
    let mut referred = Vec::new();
    let mut refer_all = false;
    let mut renamed = Vec::new();
    let mut excluded = Vec::new();
    for pair in items[1..].chunks_exact(2) {
        let key = keyword(&pair[0])?;
        if !options.insert(key) {
            return Err(error(&pair[0], "Duplicate require option"));
        }
        match key {
            "as" => {
                symbol(&pair[1])?;
                alias = Some(&pair[1]);
            }
            "refer" if clause == "require" && keyword(&pair[1]).ok() == Some("all") => {
                refer_all = true;
            }
            // ClojureScript's spellings. A macro is referred like a function.
            "include-macros" if clause == "require" && matches!(pair[1].kind, Kind::Bool(_)) => {}
            "refer-macros" if clause == "require" => referred.extend(sequence(&pair[1])?),
            "only" | "refer" if (key == "only") == use_clause => {
                // Clojure lets a name occur more than once.
                referred.extend(sequence(&pair[1])?);
            }
            "rename" => renamed = renames(&pair[1])?,
            "exclude" if matches!(clause, "use" | "require") => excluded = sequence(&pair[1])?.iter().collect(),
            _ => return Err(error(&pair[0], "Require option is not supported")),
        }
    }
    if use_clause && !options.contains("only") {
        if clause != "use" {
            return Err(error(spec, "Use requires an :only sequence"));
        }
        refer_all = true;
    }
    for name in &referred {
        symbol(name)?;
    }
    for (original, _) in &renamed {
        if !refer_all && !referred
            .iter()
            .any(|name| symbol(name).ok() == symbol(original).ok())
        {
            return Err(error(original, "Renamed name must be referred"));
        }
    }
    Ok(Requirement {
        namespace: &items[0],
        reload,
        alias,
        referred,
        refer_all,
        renamed,
        excluded,
    })
}
struct Requirement<'a> {
    reload: super::MacroReload,
    namespace: &'a Form,
    alias: Option<&'a Form>,
    referred: Vec<&'a Form>,
    refer_all: bool,
    renamed: Vec<(&'a Form, &'a Form)>,
    excluded: Vec<&'a Form>,
}
fn apply_requirement(
    env: &mut Environment,
    phase: Phase,
    requirement: &Requirement<'_>,
    expander: &mut dyn super::ExpansionHost,
) -> Result<(), Diagnostic> {
    let namespace = super::resolve::required(symbol(requirement.namespace)?);
    if !env.has_namespace(phase, namespace) {
        return Err(error(
            requirement.namespace,
            "Required namespace has no supplied declaration; use module graph preparation for source loading",
        ));
    }
    located(env.record_requirement(phase, namespace, false), requirement.namespace)?;
    if let Some(alias) = requirement.alias {
        located(env.alias(phase, symbol(alias)?, namespace), alias)?;
    }
    // Clojure libraries can supply macros and values under one public name.
    // Use the same isolated loader as :require-macros, including publication
    // after a nested native-host call. Runtime aliases already resolve macros.
    let mut macros = Vec::new();
    if phase == Phase::Runtime && super::stdlib::paired(namespace) {
        let span = requirement.namespace.span.clone();
        macros = expander.load_macro_namespace(namespace, span.clone())?;
        expander.refresh_native_environment(env, span)?;
        env.declare_macro_exports(phase, namespace, &macros)?;
        located(env.record_requirement(phase, namespace, true), requirement.namespace)?;
    } else if requirement.refer_all || !requirement.referred.is_empty() {
        // The macros that the namespace's own source defines.
        macros = env.macro_export_names(phase, namespace);
        macros.retain(|name| !env.source_macro_overridden(phase, namespace, name));
    }
    let mut names = Vec::new();
    let publics;
    if requirement.refer_all {
        match super::stdlib::paired_exports(namespace).filter(|_| phase == Phase::Runtime) {
            Some(public) => names.extend(public.iter().map(|name| (*name, requirement.namespace))),
            None => {
                publics = located(env.public_names(phase, namespace), requirement.namespace)?;
                names.extend(publics.iter().map(|name| (name.as_str(), requirement.namespace)));
            }
        }
        for name in &macros {
            if !located(expander.private_macro(namespace, name), requirement.namespace)? {
                names.push((name, requirement.namespace));
            }
        }
        for (original, _) in &requirement.renamed {
            let requested = symbol(original)?;
            if !names.iter().any(|(name, _)| *name == requested) {
                return Err(error(original, "Renamed name must be referred"));
            }
        }
    }
    for original in &requirement.referred {
        names.push((symbol(original)?, *original));
    }
    for name in &requirement.excluded {
        let excluded = symbol(name)?;
        names.retain(|(name, _)| *name != excluded);
    }
    for (name, original) in names {
        let rename = requirement.renamed.iter().find(|(old, _)| symbol(old).ok() == Some(name));
        let (local, target) = match rename {
            Some((_, new)) => (symbol(new)?, *new),
            None => (name, original),
        };
        let result = if macros.iter().any(|export| export == name) {
            env.macro_refer_with_role(phase, local, namespace, name, rename.is_some())
        } else {
            env.refer_with_role(phase, local, namespace, name, rename.is_some())
        };
        located(result, target)?;
    }
    Ok(())
}
enum CoreOption<'a> {
    Exclude(Vec<&'a Form>),
    Rename(Vec<(&'a Form, &'a Form)>),
}
fn core_options<'a>(items: &'a [Form], form: &Form) -> Result<Vec<CoreOption<'a>>, Diagnostic> {
    if items.len() % 2 != 0 {
        return Err(error(form, "Core refer option has no value"));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut options = Vec::new();
    for pair in items.chunks_exact(2) {
        let key = keyword(&pair[0])?;
        if !seen.insert(key) {
            return Err(error(&pair[0], "Duplicate core refer option"));
        }
        options.push(match key {
            "exclude" => {
                let names = sequence(&pair[1])?;
                for name in names {
                    symbol(name)?;
                }
                CoreOption::Exclude(names.iter().collect())
            }
            "rename" => CoreOption::Rename(renames(&pair[1])?),
            _ => return Err(error(&pair[0], "Core refer option is not supported")),
        });
    }
    Ok(options)
}
enum Clause<'a> {
    Require(Vec<Requirement<'a>>),
    Macros(Vec<Requirement<'a>>),
    Core(Vec<CoreOption<'a>>),
    World(&'a Form),
}
struct Header<'a> {
    name: &'a Form,
    clauses: Vec<Clause<'a>>,
}
pub(crate) fn starts_namespace(form: &Form) -> bool {
    matches!(&form.kind, Kind::List(items)
        if matches!(items.first().map(|head| &head.kind), Some(Kind::Symbol(name))
            if name.namespace.is_none() && name.name == "ns"))
}
/// Interactive forms share libspec parsing and dependency preparation with
/// ns. A standalone require extends the existing scope without resetting it.
pub(crate) fn starts_input(form: &Form) -> bool {
    starts_namespace(form) || input_call(form).is_some()
}

/// The form of a top-level `do`, or of a macro's expansion, that changes the
/// namespace. The forms after it are read in that namespace's scope, so they
/// can't be part of the same fragment. Its head is made plain, as syntax quote
/// qualifies it.
pub(crate) fn namespace_change(form: &Form, env: &Environment, phase: Phase) -> Option<Form> {
    let Kind::List(items) = &form.kind else { return None };
    let Some(Kind::Symbol(head)) = items.first().map(|head| &head.kind) else { return None };
    let name = head.name.as_str();
    if !matches!(name, "ns" | "in-ns" | "require" | "use")
        || !matches!(head.namespace.as_deref(), None | Some("clojure.core" | "suss.core" | "cljs.core")) { return None; }
    if name != "ns" && (!env.resolves_bootstrap_name(phase, head, name) || env.resolve_source_macro(phase, head).is_some()) { return None; }
    let mut form = form.clone();
    if name == "ns" && let Kind::List(items) = &mut form.kind {
        items[0].kind = Kind::Symbol(suss_reader::Symbol { namespace: None, name: "ns".into() });
    }
    Some(form)
}

fn input_call(form: &Form) -> Option<(&suss_reader::Symbol, &[Form])> {
    let Kind::List(items) = &form.kind else { return None };
    let (head, args) = items.split_first()?;
    let Kind::Symbol(name) = &head.kind else { return None };
    (matches!(name.name.as_str(), "require" | "use" | "in-ns")
        && matches!(name.namespace.as_deref(), None | Some("clojure.core" | "suss.core" | "cljs.core")))
        .then_some((name, args))
}

fn interactive_require<'a>(
    form: &'a Form, env: &Environment, phase: Phase,
) -> Result<Option<Vec<Requirement<'a>>>, Diagnostic> {
    let Some((name, specs)) = input_call(form) else { return Ok(None) };
    let clause = name.name.as_str();
    if clause == "in-ns" || !env.resolves_bootstrap_name(phase, name, clause)
        || env.resolve_source_macro(phase, name).is_some()
    {
        return Ok(None);
    }
    if specs.is_empty() {
        return Err(error(form, &format!("{clause} expects at least one quoted library")));
    }
    let mut requirements = Vec::new();
    for spec in specs {
        if let Kind::List(quoted) = &spec.kind
            && let [head, value] = quoted.as_slice()
            && symbol(head).ok() == Some("quote")
        {
            requirements.push(requirement(value, clause)?);
        } else {
            let message = if reload_flag(spec).is_some() {
                format!("Use :reload or :reload-all in a {clause} submitted as its own input")
            } else {
                format!("Interactive {clause} expects a quoted namespace or libspec")
            };
            return Err(error(spec, &message));
        }
    }
    Ok(Some(requirements))
}

fn reload_flag(form: &Form) -> Option<bool> {
    match &form.kind {
        Kind::Keyword(flag) if flag.namespace.is_none() => match flag.name.as_str() {
            "reload" => Some(false),
            "reload-all" => Some(true),
            _ => None,
        },
        _ => None,
    }
}

/// Remove the reload flags from a lone interactive require. Returns the
/// namespaces to read again and whether their dependencies are included.
pub(crate) fn take_reload(
    forms: &mut [Form], env: &Environment, phase: Phase,
) -> Result<Option<(Vec<String>, bool)>, Diagnostic> {
    let [form] = forms else { return Ok(None) };
    if input_call(form).is_none_or(|(name, args)| {
        !matches!(name.name.as_str(), "require" | "use") || !env.resolves_bootstrap_name(phase, name, &name.name)
            || env.resolve_source_macro(phase, name).is_some()
            || !args.iter().any(|arg| reload_flag(arg).is_some())
    }) {
        return Ok(None);
    }
    let Kind::List(items) = &mut form.kind else { return Ok(None) };
    let mut all = false;
    items.retain(|item| match reload_flag(item) {
        Some(dependencies) => {
            all |= dependencies;
            false
        }
        None => true,
    });
    let names = interactive_require(form, env, phase)?
        .into_iter()
        .flatten()
        .map(|spec| {
            let name = symbol(spec.namespace)?;
            located(super::resolve::valid_namespace(name), spec.namespace)?;
            Ok(name.to_owned())
        })
        .collect::<Result<_, Diagnostic>>()?;
    Ok(Some((names, all)))
}

pub(crate) fn input_dependencies(
    forms: &[Form], env: &Environment, phase: Phase, macro_imports: bool,
) -> Result<Vec<(String, std::ops::Range<usize>)>, Diagnostic> {
    if let Some(first) = forms.first()
        && let Some(requirements) = interactive_require(first, env, phase)?
    {
        return requirements.into_iter().map(|spec| {
            let name = symbol(spec.namespace)?;
            located(super::resolve::valid_namespace(name), spec.namespace)?;
            Ok((name.to_owned(), spec.namespace.span.clone()))
        }).collect();
    }
    Ok(input_header_with_macros(forms, macro_imports)?
        .map_or_else(Vec::new, |(_, _, dependencies)| dependencies))
}

fn header_with_phases(form: &Form, macro_imports: bool) -> Result<Option<Header<'_>>, Diagnostic> {
    if !starts_namespace(form) {
        return Ok(None);
    }
    let Kind::List(items) = &form.kind else { unreachable!() };
    let Some(name) = items.get(1) else {
        return Err(error(form, "Namespace name is required"));
    };
    located(super::resolve::valid_namespace(symbol(name)?), name)?;
    let mut rest = &items[2..];
    if rest
        .first()
        .is_some_and(|form| matches!(form.kind, Kind::String(_)))
    {
        rest = &rest[1..];
    }
    if rest
        .first()
        .is_some_and(|form| matches!(form.kind, Kind::Map(_)))
    {
        rest = &rest[1..];
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut clauses = Vec::new();
    for clause in rest {
        let Kind::List(items) = &clause.kind else {
            return Err(error(clause, "Namespace clause must be a list"));
        };
        let Some(head) = items.first() else {
            return Err(error(clause, "Namespace clause is empty"));
        };
        // Retained project target directive. All ordinary portable clauses still
        // use keyword heads; this directive is a target fact, never an effect.
        let key = if matches!(&head.kind, Kind::Symbol(name)
            if name.namespace.is_none() && name.name == "gen-world") {
            "gen-world"
        } else {
            keyword(head)?
        };
        if !seen.insert(key) {
            return Err(error(clause, "Duplicate namespace clause"));
        }
        clauses.push(match key {
            "gen-world" => {
                if items.len() != 2 || !matches!(items[1].kind, Kind::Keyword(_)) {
                    return Err(error(clause, "gen-world requires exactly one world keyword"));
                }
                Clause::World(&items[1])
            }
            "require" | "use" => Clause::Require(items[1..].iter().map(|spec| requirement(spec, key)).collect::<Result<_, _>>()?),
            "refer-clojure" => Clause::Core(core_options(&items[1..], clause)?),
            "require-macros" | "use-macros" if macro_imports => Clause::Macros(items[1..].iter().map(|spec| requirement(spec, key)).collect::<Result<_, _>>()?),
            "require-macros" | "use-macros" => return Err(error(clause, "Source macro imports require an isolated compiled macro session, not yet integrated")),
            _ => return Err(error(head, "Namespace clause is not supported")),
        });
    }
    Ok(Some(Header { name, clauses }))
}
/// Project selection reads the same validated header used by ordinary source
/// preparation and dependency discovery. It never expands or executes forms.
pub(crate) fn project_declaration(
    forms: &[Form],
) -> Result<Option<(String, Option<String>)>, Diagnostic> {
    let Some(first) = forms.first() else {
        return Ok(None);
    };
    let Some(header) = header_with_phases(first, true)? else {
        return Ok(None);
    };
    let world = header.clauses.iter().find_map(|clause| match clause {
        Clause::World(form) => match &form.kind {
            Kind::Keyword(key) => Some(key.to_string()),
            _ => unreachable!(),
        },
        _ => None,
    });
    Ok(Some((symbol(header.name)?.into(), world)))
}

/// A loader and ordinary source preparation share exactly the same header grammar.
pub(crate) fn input_header(
    forms: &[Form],
) -> Result<
    Option<(
        String,
        std::ops::Range<usize>,
        Vec<(String, std::ops::Range<usize>)>,
    )>,
    Diagnostic,
> {
    input_header_with_macros(forms, false)
}
pub(crate) fn input_header_with_macros(
    forms: &[Form],
    macro_imports: bool,
) -> Result<
    Option<(
        String,
        std::ops::Range<usize>,
        Vec<(String, std::ops::Range<usize>)>,
    )>,
    Diagnostic,
> {
    let Some(first) = forms.first() else {
        return Ok(None);
    };
    let Some(header) = header_with_phases(first, macro_imports)? else {
        return Ok(None);
    };
    let mut dependencies = Vec::new();
    for clause in &header.clauses {
        if let Clause::Require(requirements) = clause {
            for requirement in requirements {
                let name = symbol(requirement.namespace)?;
                located(super::resolve::valid_namespace(name), requirement.namespace)?;
                dependencies.push((name.to_owned(), requirement.namespace.span.clone()));
            }
        }
    }
    Ok(Some((
        symbol(header.name)?.to_owned(),
        header.name.span.clone(),
        dependencies,
    )))
}
pub(crate) fn dependencies(
    forms: &[Form],
) -> Result<
    (
        String,
        std::ops::Range<usize>,
        Vec<(String, std::ops::Range<usize>)>,
    ),
    Diagnostic,
> {
    input_header(forms)?.ok_or_else(|| Diagnostic {
        span: forms.first().map_or(0..0, |form| form.span.clone()),
        message: "Source module requires a leading ns declaration".into(),
    })
}
/// Consume a leading source declaration using a private compilation snapshot.
pub(crate) fn namespace(
    forms: &mut [Form],
    env: &mut Environment,
    phase: Phase,
    expander: &mut dyn super::ExpansionHost,
) -> Result<Option<Form>, Diagnostic> {
    let Some(form) = forms.first_mut() else {
        return Ok(None);
    };
    if let Some((name, args)) = input_call(form)
        && env.resolves_bootstrap_name(phase, name, "in-ns")
        && env.resolve_source_macro(phase, name).is_none()
    {
        let [Form { kind: Kind::List(quoted), .. }] = args else {
            return Err(error(form, "in-ns expects a quoted namespace symbol"));
        };
        let [head, target] = quoted.as_slice() else {
            return Err(error(form, "in-ns expects a quoted namespace symbol"));
        };
        if symbol(head)? != "quote" {
            return Err(error(form, "in-ns expects a quoted namespace symbol"));
        }
        located(env.enter_namespace(phase, symbol(target)?), target)?;
        form.kind = Kind::Symbol(suss_reader::Symbol::namespaced("suss.core", "*ns*"));
        return Ok(None);
    }
    if let Some(requirements) = interactive_require(form, env, phase)? {
        for spec in requirements {
            apply_requirement(env, phase, &spec, expander)?;
        }
        form.kind = Kind::Nil;
        return Ok(None);
    }
    let Some(header) = header_with_phases(form, expander.supports_macro_imports())? else {
        return Ok(None);
    };
    located(
        env.reset_namespace(phase, symbol(header.name)?),
        header.name,
    )?;
    for clause in &header.clauses {
        match clause {
            Clause::World(_) => {}
            Clause::Require(requirements) => {
                for requirement in requirements {
                    apply_requirement(env, phase, requirement, expander)?;
                }
            }
            Clause::Macros(requirements) => {
                for requirement in requirements {
                    let namespace = super::resolve::required(symbol(requirement.namespace)?);
                    if namespace == symbol(header.name)? && !super::stdlib::paired(namespace) {
                        // ClojureScript's way to use a namespace's own macros,
                        // which a Suss source can always do. Only a bundled
                        // library has them in another source.
                        if let Some(alias) = requirement.alias {
                            located(env.alias(phase, symbol(alias)?, namespace), alias)?;
                        }
                        continue;
                    }
                    let exports = expander.load_macro_namespace_with_policy(
                        namespace,
                        requirement.reload,
                        requirement.namespace.span.clone(),
                    )?;
                    expander.refresh_native_environment(env, requirement.namespace.span.clone())?;
                    env.declare_macro_exports(phase, namespace, &exports)?;
                    located(env.record_requirement(phase, namespace, true), requirement.namespace)?;
                    if let Some(alias) = requirement.alias {
                        located(env.macro_alias(phase, symbol(alias)?, namespace), alias)?;
                    }
                    for original in &requirement.referred {
                        let name = symbol(original)?;
                        let rename = requirement.renamed.iter().find(|(old, _)| symbol(old).ok() == Some(name));
                        let target = rename.map_or(*original, |(_, new)| *new);
                        located(
                            env.macro_refer_with_role(phase, symbol(target)?, namespace, name, rename.is_some()),
                            target,
                        )?;
                    }
                }
            }
            Clause::Core(options) => {
                for option in options {
                    match option {
                        CoreOption::Exclude(names) => {
                            for name in names {
                                located(env.exclude_core(phase, symbol(name)?), name)?;
                            }
                        }
                        CoreOption::Rename(names) => {
                            for (old, new) in names {
                                located(env.exclude_core(phase, symbol(old)?), old)?;
                                let original = symbol(old)?;
                                let local = symbol(new)?;
                                if !env.has_binding(phase, "suss.core", original)
                                    && expander.supports_macro_imports()
                                {
                                    // Macro-only core names have no ordinary value/cell.
                                    // Import the actual isolated host's export catalog.
                                    let exports = expander
                                        .load_macro_namespace("suss.core", old.span.clone())?;
                                    if exports.iter().any(|name| name == original) {
                                        env.declare_macro_exports(phase, "suss.core", &exports)?;
                                        located(
                                            env.macro_refer_with_role(
                                                phase,
                                                local,
                                                "suss.core",
                                                original,
                                                true,
                                            ),
                                            new,
                                        )?;
                                        continue;
                                    }
                                }
                                located(
                                    env.refer_with_role(phase, local, "suss.core", original, true),
                                    new,
                                )?;
                            }
                        }
                    }
                }
            }
        }
    }
    let directive = form.clone();
    form.kind = Kind::Nil;
    Ok(Some(directive))
}

/// Discover namespace edges without treating a Macro dependency as a Runtime
/// declaration or marking it initialized. Actual phase execution belongs to the
/// compiled host; ordinary preparation keeps rejecting unavailable macro imports.
pub(crate) fn phase_dependencies(
    forms: &[Form],
    phase: Phase,
) -> Result<
    (
        String,
        std::ops::Range<usize>,
        Vec<(Phase, String, std::ops::Range<usize>)>,
    ),
    Diagnostic,
> {
    let first = forms.first().ok_or_else(|| Diagnostic {
        span: 0..0,
        message: "Source module requires a leading ns declaration".into(),
    })?;
    let header = header_with_phases(first, true)?
        .ok_or_else(|| error(first, "Source module requires a leading ns declaration"))?;
    let mut dependencies = Vec::new();
    for clause in header.clauses {
        let (target_phase, requirements) = match clause {
            Clause::Require(requirements) => (phase, requirements),
            Clause::Macros(requirements) => (Phase::Macro, requirements),
            Clause::Core(_) | Clause::World(_) => continue,
        };
        for requirement in requirements {
            let name = symbol(requirement.namespace)?;
            located(super::resolve::valid_namespace(name), requirement.namespace)?;
            dependencies.push((
                target_phase,
                name.to_owned(),
                requirement.namespace.span.clone(),
            ));
        }
    }
    Ok((
        symbol(header.name)?.into(),
        header.name.span.clone(),
        dependencies,
    ))
}
