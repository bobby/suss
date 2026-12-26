#!/usr/bin/env python3
"""Validate the human review overlay against current, pinned source declarations.

Reads a strict EDN data subset. It does not execute forms or infer portability.
"""
import argparse
import hashlib
import json
import re
from dataclasses import dataclass
from pathlib import Path

from cljs_inventory import PIN, ROOT, SOURCES, Scanner, bare, declarations, inventory_records


@dataclass(frozen=True)
class Keyword:
    name: str


def keyword(name):
    return Keyword(':' + name)


def data(form):
    if form.kind == 'string':
        # EDN strings and JSON strings share these escapes; reject anything else.
        return json.loads(form.text)
    if form.kind == 'atom':
        if form.text.startswith(':'):
            return Keyword(form.text)
        if form.text in ('nil', 'true', 'false'):
            return {'nil': None, 'true': True, 'false': False}[form.text]
        if form.text.isascii() and form.text.isdecimal():
            return int(form.text)
    if form.kind == 'vector':
        return [data(child) for child in form.children]
    if form.kind == 'map':
        if len(form.children) % 2:
            raise ValueError('EDN map requires key/value pairs')
        result = {}
        for key, value in zip(form.children[::2], form.children[1::2]):
            key = data(key)
            if not isinstance(key, (str, Keyword)):
                raise ValueError('review map keys must be strings or keywords')
            if key in result:
                raise ValueError(f'duplicate review map key: {key}')
            result[key] = data(value)
        return result
    raise ValueError(f'unsupported review data form: {form.kind} {form.text}')


def fields(value, names, label):
    expected = {keyword(name) for name in names.split()}
    if not isinstance(value, dict) or value.keys() != expected:
        raise ValueError(f'{label} requires exactly these fields: {names}')
    return {name: value[keyword(name)] for name in names.split()}


def text(value, label):
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f'{label} must be a nonempty string')


def text_list(value, label):
    if not isinstance(value, list):
        raise ValueError(f'{label} must be a vector')
    for item in value:
        text(item, label)
    if len(value) != len(set(value)):
        raise ValueError(f'{label} contains duplicates')


def choice(value, choices, label):
    if not isinstance(value, Keyword) or value not in {keyword(name) for name in choices.split()}:
        raise ValueError(f'{label} must be one of: {choices}')


SUITE_PREFIX = 'clojure-test-suite:'
SUITE_REFERENCE = ROOT / 'tests/oracle/clojure-test-suite-observations.json'


def suite_identities(path=SUITE_REFERENCE):
    """Test and assertion IDs a review may cite as `clojure-test-suite:<id>`."""
    reference = json.loads(path.read_text())
    return set(reference['tests']) | {entry['id'] for entry in reference['assertions']}


def validate(source, records, suite_ids=None):
    forms = Scanner(source).all()
    if len(forms) != 1:
        raise ValueError('review overlay must contain exactly one data form')
    overlay = fields(data(forms[0]), 'schema upstream-commit reviews', 'overlay')
    if type(overlay['schema']) is not int or overlay['schema'] != 1:
        raise ValueError('unsupported review schema')
    if overlay['upstream-commit'] != PIN:
        raise ValueError('review upstream commit differs from inventory pin')
    reviews = overlay['reviews']
    if not isinstance(reviews, dict):
        raise ValueError('reviews must be an ID-keyed map')
    definitions = {record['id']: record for record in records}
    if len(definitions) != len(records):
        raise ValueError('duplicate generated declaration IDs')
    for identity, entry in reviews.items():
        if not isinstance(identity, str) or identity not in definitions:
            raise ValueError(f'unknown review declaration ID: {identity}')
        review = fields(entry, 'source-sha256 visibility arities dependencies classification rationale status adaptation-path alternative tests', identity)
        if review['source-sha256'] != definitions[identity]['sha256']:
            raise ValueError(f'stale source hash for {identity}')
        choice(review['visibility'], 'public private generated', 'visibility')
        choice(review['classification'], 'portable adapted host-specific', 'classification')
        choice(review['status'], 'unimplemented in-progress implemented excluded', 'status')
        text(review['rationale'], 'rationale')
        text_list(review['dependencies'], 'dependencies')
        text_list(review['tests'], 'tests')
        for reference in review['tests']:
            if reference.startswith(SUITE_PREFIX):
                cited = reference[len(SUITE_PREFIX):]
                if suite_ids is None:
                    suite_ids = suite_identities()
                if cited not in suite_ids:
                    raise ValueError(f'unknown clojure-test-suite test or assertion: {cited}')
        for name in ('adaptation-path', 'alternative'):
            if review[name] is not None:
                text(review[name], name)
        arities = review['arities']
        if definitions[identity].get('kind') in {'defn', 'defn-', 'defmacro', 'defmacro-'} and arities is None:
            raise ValueError('function/macro review requires explicit arities')
        if arities is not None:
            arities = fields(arities, 'fixed variadic-min', 'arities')
            fixed = arities['fixed']
            if not isinstance(fixed, list) or any(type(n) is not int or n < 0 for n in fixed):
                raise ValueError('fixed arities must be nonnegative integers')
            if fixed != sorted(set(fixed)):
                raise ValueError('fixed arities must be sorted and unique')
            minimum = arities['variadic-min']
            if minimum is not None and (type(minimum) is not int or minimum < 0):
                raise ValueError('variadic minimum must be a nonnegative integer or nil')
            if not fixed and minimum is None:
                raise ValueError('callable review requires at least one arity')
        if review['classification'] == keyword('adapted') and review['adaptation-path'] is None:
            raise ValueError('adapted review requires an adaptation path')
        if review['status'] == keyword('implemented') and not review['tests']:
            raise ValueError('implemented review requires test evidence references')
        if review['status'] == keyword('excluded'):
            if review['classification'] != keyword('host-specific') or review['alternative'] is None:
                raise ValueError('exclusion requires host-specific classification and an alternative')
    return len(reviews), len(definitions) - len(reviews)


def signature(vectors):
    fixed = set()
    minimum = None
    for vector in vectors:
        if vector.kind != 'vector':
            raise ValueError('expected parameter vector')
        args = [bare(arg).text for arg in vector.children]
        if '&' in args:
            minimum = args.index('&')
        else:
            fixed.add(len(args))
    return {keyword('fixed'): sorted(fixed), keyword('variadic-min'): minimum}


def declaration_shape(kind, form, source):
    """Read top-level declarations only, excluding strings and attributes."""
    params = list(form.children[2:])
    attributes = source[form.start:form.children[1].end]
    while params and bare(params[0]).kind in ('map', 'string'):
        attr = params.pop(0)
        if bare(attr).kind == 'map':
            attributes += source[attr.start:attr.end]
    public = not (kind.endswith('-') or ':private' in attributes)
    arities = None
    members = {}
    if kind in ('defn', 'defmacro', 'defn-', 'defmacro-'):
        first = bare(params[0])
        arities = signature([first] if first.kind == 'vector' else
                            [bare(p.children[0]) for p in params if p.kind == 'list'])
    elif kind == 'defprotocol':
        for method in params:
            if method.kind == 'list':
                members[bare(method.children[0]).text] = signature(
                    bare(v) for v in method.children[1:] if bare(v).kind == 'vector')
    elif kind in ('deftype', 'defrecord'):
        members['->' + bare(form.children[1]).text] = signature([bare(params[0])])
    return public, arities, members


# Pinned array reads js/arguments despite its dummy parameter. The macro
# definition helper receives two implicit arguments. Clojure newline takes
# no Closure printer options. The other adaptations follow Clojure for
# timeout deref, resolution environments and live namespaces. Keep the
# pinned and caller signatures separately visible in the report.
CALLER_ARITIES = {
    # A variadic tail in the upstream definition diagnoses extra branches.
    'macro:if-let:339': ([2, 3], None),
    'macro:if-some:517': ([2, 3], None),
    'runtime:array:477': ([], 0),
    'runtime:create-ns:12173': ([1], None),
    'runtime:deref:1537': ([1, 3], None),
    'macro:defn:3364': ([], 1),
    'macro:resolve:3486': ([1, 2], None),
    'macro:defmacro:3440': ([], 1),
    'runtime:newline:10589': ([0], None),
    # JVM unchecked arithmetic uses binary functions for these names.
    'runtime:unchecked-add:2861': ([2], None),
    'runtime:unchecked-add-int:2868': ([2], None),
    'runtime:unchecked-divide-int:2885': ([2], None),
    'runtime:unchecked-multiply:2898': ([2], None),
    'runtime:unchecked-multiply-int:2905': ([2], None),
    'runtime:unchecked-subtract:2923': ([2], None),
    'runtime:unchecked-subtract-int:2930': ([2], None),
    'macro:unchecked-add:1101': ([2], None),
    'macro:unchecked-add-int:1104': ([2], None),
    'macro:unchecked-divide-int:1113': ([2], None),
    'macro:unchecked-multiply:1122': ([2], None),
    'macro:unchecked-multiply-int:1125': ([2], None),
    'macro:unchecked-subtract:1137': ([2], None),
    'macro:unchecked-subtract-int:1140': ([2], None),
}


def check_reference(reference, root=ROOT):
    if reference.startswith(SUITE_PREFIX):
        return  # Already checked against pinned assertion IDs in validate.
    path, _, test = reference.partition('::')
    target = (root / path).resolve()
    if not target.is_relative_to(root) or not target.is_file():
        raise ValueError(f'missing evidence file: {reference}')
    if test and f'fn {test}(' not in target.read_text():
        raise ValueError(f'missing test: {reference}')


# Suss caches failed delays and the latest multimethod dispatch in fields.
# Show both the public factory accepted here and the pinned upstream shape.
FACTORY_ARITIES = {'runtime:Delay:10919': 3, 'runtime:MultiFn:11474': 10}


def public_status(review, identity):
    if review['status'] not in (keyword('implemented'), keyword('excluded')):
        raise ValueError(f'public declaration is not implemented: {identity}')


def caller_counts(form, name, direct=True):
    """Read syntactic call sites. Evaluation remains the corpus runner's job."""
    if form.kind in ('discard', 'quote', 'syntax-quote'):
        return
    parent = None
    if form.kind == 'list' and form.children:
        head = bare(form.children[0]).text
        parent = head.split('/')[-1] if head else None
        if parent == 'quote':
            return
        if direct and head in (name, 'clojure.core/' + name, 'cljs.core/' + name, 'suss.core/' + name):
            yield len(form.children) - 1
    for i, child in enumerate(form.children):
        # A threaded step receives an extra argument. Protocol implementations
        # declare a method. Calls inside their argument forms and bodies count.
        thread = (parent in ('->', '->>', 'some->', 'some->>') and i >= 2 or
                  parent in ('cond->', 'cond->>') and i >= 3 and i % 2 == 1)
        method = parent in ('reify', 'deftype', 'defrecord', 'defprotocol', 'extend-type', 'extend-protocol')
        yield from caller_counts(child, name, not (thread or method))


def invoke_counts(form):
    """An IFn method takes its receiver implicitly at the call site."""
    if form.kind != 'list' or len(form.children) < 3 or form.children[0].text != 'let':
        return
    bindings = form.children[1].children
    for symbol, value in zip(bindings[::2], bindings[1::2]):
        if value.kind != 'list' or [x.text for x in value.children[:2]] != ['reify', 'IFn']:
            continue
        signatures = {len(m.children[1].children) for m in value.children[2:]
                      if len(m.children) >= 2 and m.children[0].text == '-invoke'
                      and m.children[1].kind == 'vector'}
        for body in form.children[2:]:
            for count in caller_counts(body, symbol.text):
                if count + 1 in signatures:
                    yield count + 1


def verify_call(source, name, key, reference):
    forms = Scanner(source).all()
    if name == '-invoke':
        counts = [n for f in forms for n in invoke_counts(f)]
    else:
        counts = [n for f in forms for n in caller_counts(f, name)]
    if key.endswith('+'):
        matches = any(n > int(key[:-1]) for n in counts)
    else:
        matches = int(key) in counts
    if not matches:
        raise ValueError(f'no {name}/{key} call in {reference}')


def verify_rust_test(name, key, reference, root):
    check_reference(reference, root)
    path, test = reference.split('::')
    source = (root / path).read_text()
    function = re.search(rf'(?m)^#\[test\]\s*fn {re.escape(test)}\(\) \{{', source)
    if not function:
        raise ValueError(f'expected a named Rust test: {reference}')
    body = source[function.end():].split('\n}')[0]
    # The compiler integrates dt->et when lowering types and records.
    target = {'3': 'deftype', '4': 'defrecord'}[key] if name == 'dt->et' else name
    if target not in body:
        raise ValueError(f'no {target} evidence in {reference}')


def verify_arity_evidence(rows, evidence, root=ROOT):
    """Join caller arities to concrete cases or Rust test functions."""
    corpus_cases = {}
    expected = set()
    for row in rows:
        if row['status'] == keyword('excluded'):
            continue
        tests = {}
        for name, arities in [(row['name'], row['arities']), *row['members'].items()]:
            if not arities:
                continue
            keys = [str(n) for n in arities[keyword('fixed')]]
            minimum = arities[keyword('variadic-min')]
            if minimum is not None:
                keys.append(f'{minimum}+')
            tests[name] = {}
            for key in keys:
                expected.add((name, key))
                reference = evidence.get(name, {}).get(key)
                if not isinstance(reference, str) or not reference:
                    raise ValueError(f'missing arity evidence: {name}/{key}')
                path, marker, case = reference.partition('#')
                if marker:
                    if path not in corpus_cases:
                        check_reference(path, root)
                        cases = json.loads((root / path).read_text())['cases']
                        corpus_cases[path] = {c['id']: c['source'] for c in cases if 'threw' not in c}
                    if case not in corpus_cases[path]:
                        raise ValueError(f'missing successful corpus case: {reference}')
                    # destructure is integrated into the compiler's binder.
                    if name != 'destructure':
                        verify_call(corpus_cases[path][case], name, key, reference)
                elif '.rs::' in reference:
                    verify_rust_test(name, key, reference, root)
                else:
                    raise ValueError(f'expected a case or a named test: {reference}')
                tests[name][key] = reference
        row['arity-evidence'] = tests
    extra = {(name, key) for name, keys in evidence.items() for key in keys} - expected
    if extra:
        raise ValueError(f'unused arity evidence: {sorted(extra)}')


def public_report(source, records):
    """Check evidence links and declaration shapes, without claiming tests ran."""
    reviews = data(Scanner(source).all()[0])[keyword('reviews')]
    shapes = {}
    for path in SOURCES:
        upstream = (ROOT / 'clojurescript' / path).read_text()
        for top in Scanner(upstream).all():
            for kind, name, form, _ in declarations(top):
                digest = hashlib.sha256(upstream[form.start:form.end].encode()).hexdigest()
                shapes[digest] = declaration_shape(kind, form, upstream)
    rows = []
    for record in records:
        identity = record['id']
        if identity not in reviews:
            raise ValueError(f'unassessed declaration: {identity}')
        review = {k.name[1:]: v for k, v in reviews[identity].items()}
        public, arities, members = shapes[record['sha256']]
        if public != (review['visibility'] == keyword('public')):
            raise ValueError(f'visibility differs from source: {identity}')
        if not public:
            continue
        public_status(review, identity)
        upstream_members = members
        if identity in FACTORY_ARITIES:
            factory = '->' + record['name']
            members = {factory: {keyword('fixed'): [FACTORY_ARITIES[identity]], keyword('variadic-min'): None}}
        expected = arities
        if identity in CALLER_ARITIES:
            fixed, minimum = CALLER_ARITIES[identity]
            expected = {keyword('fixed'): fixed, keyword('variadic-min'): minimum}
        if expected and expected != review['arities']:
            raise ValueError(f'caller arities differ from review: {identity}')
        if review['status'] != keyword('excluded'):
            if not review['tests']:
                raise ValueError(f'public declaration lacks evidence: {identity}')
            for reference in review['tests']:
                check_reference(reference)
            if review['adaptation-path']:
                check_reference(review['adaptation-path'])
        rows.append(dict(record, **review, upstream=arities, members=members,
                         **{'upstream-members': upstream_members}))
    verify_arity_evidence(rows, json.loads((ROOT / 'docs/compatibility/arity-evidence.json').read_text()))
    return rows


JVM_INVENTORY = ROOT / 'docs/compatibility/jvm-core.json'
JVM_PUBLIC_SHA256 = '24f57640adddce3f86af501cffd87252e4a8ba66f85e9ef857d422e4fc117c88'


def jvm_report(rows, inventory):
    """Review each JVM public absent from the pinned CLJS public surface once."""
    names = inventory['public']
    digest = hashlib.sha256(('\n'.join(names) + '\n').encode()).hexdigest()
    if inventory['version'] != '1.12.6' or digest != JVM_PUBLIC_SHA256:
        raise ValueError('stale clojure.core public snapshot')
    shared = {row['name'] for row in rows}
    shared.update(member for row in rows for member in row['members'])
    missing = set(names) - shared
    reviewed = {}
    for group in inventory['groups']:
        excluded = 'rationale' in group
        fields = {'rationale', 'alternative'} if excluded else {'behavior'}
        if set(group) != fields | {'names'} or not group['names']:
            raise ValueError('invalid JVM review group')
        for key in fields:
            text(group[key], 'JVM review ' + key)
        for name in group['names']:
            if name not in missing:
                raise ValueError(f'duplicate or unexpected JVM review for {name}')
            missing.remove(name)
            reviewed[name] = dict(name=name, status='excluded' if excluded else 'implemented',
                                  **{key: group[key] for key in sorted(fields)})
    if missing:
        raise ValueError(f'missing JVM public reviews for {sorted(missing)}')
    return [reviewed[key] for key in sorted(reviewed)]


def printable(value):
    if isinstance(value, dict):
        return {printable(k): printable(v) for k, v in value.items()}
    if isinstance(value, list):
        return [printable(v) for v in value]
    return value.name[1:] if isinstance(value, Keyword) else value


BLOB = 'https://github.com/bobby/suss/blob/main/'
COMPATIBILITY = ROOT / 'docs/compatibility'
PAGE_HEADER = '<!-- Generated by scripts/cljs_reviews.py --write-pages -->\n\n'


def names_table(rows, fields):
    """Group declarations with the same explanation and retain the phase."""
    groups = {}
    for row in rows:
        key = tuple(row[field] for field in fields)
        groups.setdefault(key, []).append(row['name'])
    yield '| Names | ' + ' | '.join(field.capitalize() for field in fields) + ' |'
    yield '| --- |' + ' --- |' * len(fields)
    for key, names in sorted(groups.items(), key=lambda item: min(item[1])):
        names = ', '.join(f'`{name}`' for name in sorted(names))
        cells = [v.replace('|', r'\|').replace('\n', ' ').replace('*', r'\*') for v in key]
        yield '| ' + ' | '.join([names, *cells]) + ' |'
    yield ''


def compatibility_page(rows, jvm, differences):
    excluded = [row for row in rows if row['status'] == 'excluded']
    evidence = {(name, key) for row in rows for name, calls in row.get('arity-evidence', {}).items()
                for key in calls}
    lines = [(COMPATIBILITY / 'core-behavior.md').read_text().rstrip(), '',
             '## Library functions', '']
    libraries = {}
    for entry in Scanner((COMPATIBILITY / 'library-publics.edn').read_text()).all():
        lib, name, _ = entry.children
        libraries.setdefault("core.reducers" if lib.text == "reducers" else lib.text, []).append(name.text)
    for lib, names in sorted(libraries.items()):
        lines.extend([f'### `clojure.{lib}`', '', ', '.join(f'`{n}`' for n in sorted(names)), ''])
    lines.extend(['## Scope of the core inventory', '',
                  f'The [pinned ClojureScript source](https://github.com/clojure/clojurescript/tree/{PIN}) '
                  f'contributes {len(rows)} public declarations. {len(excluded)} upstream declarations '
                  f'are excluded. The [arity index]({BLOB}docs/compatibility/arity-evidence.json) '
                  f'links {len(evidence)} distinct name and arity combinations to corpus cases or named tests. '
                  'It includes protocol methods and protected constructor checks. A covered arity can '
                  'still differ on particular inputs.', '',
                  'An exclusion applies to the specified source declaration. For example, Suss '
                  'provides its own dynamic `*ns*` and namespace objects. Check the alternative '
                  'before removing a call.', ''])
    for phase in sorted({row['phase'] for row in excluded}):
        phase_rows = [row for row in excluded if row['phase'] == phase]
        lines.extend([f'### {phase.capitalize()} exclusions ({len(phase_rows)})', '',
                      *names_table(phase_rows, ('rationale', 'alternative'))])
    lines.extend(['## Additional Clojure 1.12.6 names', '',
                  f'The public JVM namespace contributes {len(jvm)} more names after accounting '
                  'for the declarations, protocol methods and constructors above.', ''])
    for status, label, fields in [('implemented', 'Adaptations', ('behavior',)),
                                  ('excluded', 'Exclusions', ('rationale', 'alternative'))]:
        selected = [row for row in jvm if row['status'] == status]
        lines.extend([f'### {label} ({len(selected)})', '', *names_table(selected, fields)])
    lines.extend(['## Vendored suite differences', '',
                  f'The [reviewed list]({BLOB}docs/compatibility/suite-differences.json) '
                  'links individual assertions and failed namespace loads to the following '
                  'decisions and open questions. A matching baseline includes these failures.', ''])
    for group in differences:
        link = group['reference']
        if link.startswith('docs/'):
            reference = f'[Design decision]({BLOB}{link})'
        else:
            reference = f'[Issue #{link.split("/")[-1]}]({link})'
        lines.extend([f'- {group["summary"]} {reference}', ''])
    return PAGE_HEADER + '\n'.join(lines)


def migration_page():
    guide = ROOT / 'docs/runtime/core-migration.md'

    def resolve_link(match):
        path, fragment, anchor = match[1].partition('#')
        target = (guide.parent / path).resolve().relative_to(ROOT)
        return f']({BLOB}{target.as_posix()}{fragment}{anchor})'

    return PAGE_HEADER + re.sub(r'\]\((?!https?://|#)([^)]+)\)', resolve_link, guide.read_text())


def check_pages(rows, jvm, write):
    differences = json.loads((COMPATIBILITY / 'suite-differences.json').read_text())
    pages = {'core-compatibility.md': compatibility_page(printable(rows), jvm, differences),
             'core-migration.md': migration_page()}
    for filename, content in pages.items():
        target = ROOT / 'website/src' / filename
        if write:
            target.write_text(content)
        elif not target.is_file() or target.read_text() != content:
            raise ValueError(f'{filename} is stale. Run python3 scripts/cljs_reviews.py --write-pages')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--reviews', type=Path, default=ROOT / 'docs/compatibility/reviews.edn')
    parser.add_argument('--check-public', action='store_true', help='verify all public evidence links and arities')
    parser.add_argument('--report', action='store_true', help='emit the checked public inventory as JSON')
    parser.add_argument('--write-pages', action='store_true', help='regenerate the two compatibility pages')
    args = parser.parse_args()
    source, records = args.reviews.read_text(), inventory_records()
    reviewed, unassessed = validate(source, records)
    if args.check_public or args.report or args.write_pages:
        rows = public_report(source, records)
        jvm = jvm_report(rows, json.loads(JVM_INVENTORY.read_text()))
        if args.check_public or args.write_pages:
            check_pages(rows, jvm, args.write_pages)
        if args.report:
            print(json.dumps(printable(dict(pin=PIN, public=rows, jvm=jvm)), ensure_ascii=False, indent=2))
            return
        print(f'{len(jvm)} additional clojure.core names, {sum(r["status"] == "excluded" for r in jvm)} exclusions')
        excluded = sum(row['status'] == keyword('excluded') for row in rows)
        print(f'{len(rows)} public declarations, {excluded} host exclusions')
    print(f'Review overlay verified: {reviewed} reviewed, {unassessed} unassessed declarations')


if __name__ == '__main__':
    main()
