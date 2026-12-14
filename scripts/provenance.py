#!/usr/bin/env python3
"""Verify retained forms and their adaptations against the pinned upstream checkout."""
from functools import cache
import re

from core_import import (PIN, ROOT, Scanner, adapt_form, digest, extract_forms,
                         json_data, pinned_file, repository_file)
from sorted_tree_adaptations import NAMES, CLASSES, adapt
from tree_node_registration import expand

RUNTIME = 'src/main/cljs/cljs/core.cljs'
GROUPS = {
    'error-constructors': 8,
    'sorted-comparator-prerequisites': 3,
    'sorted-tree-nodes': 19,
    'sorted-tree-collections': 57,
}


def read(path):
    return json_data(repository_file(ROOT, path).read_text())


@cache
def source(path):
    return pinned_file(ROOT, path)


@cache
def declarations(path, phase):
    return extract_forms(source(path).decode(), phase, path)


@cache
def top_forms(path):
    text = source(path).decode()
    return {text.count('\n', 0, f.start) + 1: text[f.start:f.end] for f in Scanner(text).all()}


def original(entry):
    path = entry['source'].removeprefix('clojurescript/')
    phase = entry.get('id', 'anonymous').split(':')[0]
    if phase == 'anonymous':
        raw = top_forms(path)[entry['line']]
    else:
        form = declarations(path, phase)[entry['id']]
        if form['line'] != entry['line']:
            raise ValueError(f"wrong source line for {entry['id']}")
        raw = form['form']
    if (entry['line'] + raw.count('\n') != entry['end-line']
            or digest(raw.encode()) != entry['sha256']):
        raise ValueError(f"wrong source bytes or range for {entry['retained']}")
    retained = repository_file(ROOT, entry['retained']).read_bytes()
    if retained != (raw + '\n').encode() or digest(retained) != entry['retained-file-sha256']:
        raise ValueError(f"wrong retained form in {entry['retained']}")
    return raw


IDENTITIES = ['runtime:vary-meta:4171', 'runtime:fnil:4526', 'runtime:update-in:5530', 'runtime:group-by:11244']

def replacement(raw, name):
    tree = Scanner(raw).all()[0]
    children = tree.children
    if children[0].text != 'defn' or children[1].text != name or children[2].kind != 'string':
        raise ValueError('source declaration shape')
    start = children[3].start
    body = raw[start:tree.end - 1]
    if name == 'fnil':
        positions = []
        def walk(node):
            if node.kind == 'atom' and node.text == 'nil?':
                positions.append((node.start, node.end))
            for child in node.children:
                walk(child)
        for node in children[3:]: walk(node)
        for first, last in reversed(positions):
            body = body[:first - start] + 'suss.bootstrap/nil?' + body[last - start:]
    return '(def ' + name + '\n  ' + raw[children[2].start:children[2].end] + '\n  (fn ' + body + '))'

def methods(raw):
    top = Scanner(raw).all()[0]
    result, section = [], None
    for child in top.children[3:]:
        if child.kind == 'atom': section = child.text
        elif child.kind == 'list':
            result.append({'section': section, 'name': child.children[0].text,
                           'arguments': raw[child.children[1].start:child.children[1].end]})
    return result

def complete_adaptation(original, name):
    """Only the enumerated source expansions are allowed; no branch deletion."""
    adapted = original
    if adapted.startswith('(defn- ' + name + ' '):
        adapted = adapted.replace('(defn- ' + name + ' ', '(def ^:private ' + name + '\n  (fn ', 1) + ')'
    def chain(match):
        value = match.group(1)
        for field in match.group(2).split(): value = '(.' + field + ' ' + value + ')'
        return value
    adapted = re.sub(r'\(\.\. ([a-zA-Z-]+) ((?:-[a-zA-Z]+ ?)+)\)', chain, adapted)
    adapted = adapted.replace('(js/Error.', '(suss.bootstrap/error')
    adapted = adapted.replace('#js [key val]', '(cljs.core/array key val)').replace('#js [val key]', '(cljs.core/array val key)')
    adapted = adapted.replace('(nil? ', '(suss.bootstrap/nil? ').replace('(== ', '(cljs.core/== ')
    adapted = adapted.replace('(caching-hash coll hash-ordered-coll __hash)',
        '(let [cached-hash__ __hash]\n                   (if (suss.bootstrap/nil? cached-hash__)\n                     (let [computed-hash__ (hash-ordered-coll coll)]\n                       (set! __hash computed-hash__)\n                       computed-hash__)\n                     cached-hash__))')
    adapted = adapted.replace('(-nth node ', '(suss.bootstrap/direct-protocol-call IIndexed -nth node ')
    return adapted.replace('(-assoc-n [key val] ', '(suss.bootstrap/direct-protocol-call IVector -assoc-n [key val] ')


def structure(text):
    top, = Scanner(text).all()
    fields = top.children[2]
    return {'fields': text[fields.start:fields.end], 'methods': methods(text),
            'protocol-markers': [c.text for c in top.children[3:] if c.kind == 'atom']}


def check_class(folder, name, raw, adapted):
    inventory = read(f'{folder}/dependency-ledger.json')
    expected = structure(raw)
    if 'node-structure' in inventory:
        fields = inventory['node-structure'][name]
        recorded = {'fields': fields['fields'], 'protocol-markers': fields['sections'],
                    'methods': inventory['node-method-inventory'][name]}
    else:
        recorded = inventory['class-structure'][name]
    if expected != recorded:
        raise ValueError(f'stale upstream class structure for {name}')
    if name in ('PersistentTreeMap', 'PersistentTreeSet'):
        expected['methods'] = [m for m in expected['methods']
                               if m['name'] not in ('keys', 'values', 'entries')]
    if structure(adapted) != expected:
        raise ValueError(f'changed fields, protocols or method signatures for {name}')


def check_adaptation(group, entry, raw, recipe):
    patch = read(entry['patch'])
    if 'id' not in entry:
        expected = expand(raw)
        actual = patch['replacement']
        if patch['source-sha256'] != entry['sha256']:
            raise ValueError('wrong registration source')
    else:
        identity = entry['id']
        name = identity.split(':')[1]
        if entry.get('retained-only'):
            if identity in recipe or 'es6' not in name.lower():
                raise ValueError(f'unexpected retired form {identity}')
        elif recipe[identity]['patch'] != entry['patch']:
            raise ValueError(f'wrong patch selected for {identity}')
        actual = adapt_form(raw, name, patch)
        expected = actual
        if group == 'sorted-tree-collections':
            expected = adapt(raw, name)
        if group == 'sorted-tree-nodes':
            expected = complete_adaptation(raw, name)
        if name in CLASSES or name in ('BlackNode', 'RedNode'):
            check_class(f'docs/compatibility/{group}', name, raw, actual)
    if actual != expected or digest(actual.encode()) != entry['adapted-form-sha256']:
        raise ValueError(f"unexpected adaptation in {entry['patch']}")


def verify_group(group, recipe):
    folder = f'docs/compatibility/{group}'
    ledger = read(f'{folder}/provenance.json')
    if ledger['upstream'] != PIN or ledger['license'] != 'EPL-1.0':
        raise ValueError(f'{group}: wrong pin or license')
    if 'source-file-sha256' in ledger and ledger['source-file-sha256'] != digest(source(RUNTIME)):
        raise ValueError(f'{group}: wrong source digest')
    notice = repository_file(ROOT, f'{folder}/NOTICE').read_text().rstrip('\n')
    if notice != source(RUNTIME).decode().split('\n\n')[0]:
        raise ValueError(f'{group}: wrong copyright notice')
    entries = ledger['forms'] + ledger.get('macros', []) + ledger.get('anonymous-parents', [])
    if len({row['retained'] for row in entries}) != len(entries) or len(entries) != GROUPS[group]:
        raise ValueError(f'{group}: missing or duplicate forms')
    if group == 'sorted-tree-collections' and [row['name'] for row in ledger['forms']] != NAMES:
        raise ValueError('wrong sorted tree declarations')
    if group.startswith('sorted-'):
        for row in ledger['forms']:
            if 'patch' not in row:
                raise ValueError(f"missing patch for {row['id']}")
    for entry in entries:
        if entry.get('label') == 'full-IComparable' and 'patch' not in entry:
            raise ValueError('missing IComparable expansion')
        raw = original(entry)
        if 'patch' in entry:
            check_adaptation(group, entry, raw, recipe)


def verify():
    license_bytes = source('epl-v10.html')
    for folder in ('runtime/core-import', 'docs/compatibility/error-constructors'):
        if repository_file(ROOT, f'{folder}/epl-v10.html').read_bytes() != license_bytes:
            raise ValueError(f'{folder}: wrong EPL license')
    selection = read('docs/compatibility/core-import.json')
    recipe = {entry['id']: entry for entry in selection['forms']}
    if selection['upstream-commit'] != PIN or len(recipe) != len(selection['forms']):
        raise ValueError('wrong pin or duplicate core import')
    for identity in IDENTITIES:
        entry = recipe[identity]
        form = declarations(RUNTIME, 'runtime')[identity]
        raw = form['form']
        patch = read(entry['patch'])
        if (entry['source-sha256'] != digest(raw.encode())
                or adapt_form(raw, form['name'], patch) != replacement(raw, form['name'])):
            raise ValueError(f'{identity}: incomplete record helper adaptation')
    for group in GROUPS:
        verify_group(group, recipe)


if __name__ == '__main__':
    verify()
    print(f'Verified {sum(GROUPS.values())} retained forms, {len(IDENTITIES)} helpers and EPL licenses')
