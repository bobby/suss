#!/usr/bin/env python3
"""Verify retained forms and their adaptations against the pinned upstream checkout."""
from functools import cache
import re
import json
import difflib
import hashlib
from pathlib import Path

from cljs_inventory import bare, declarations as reader_declarations
from core_import import exact

from core_import import (PIN, ROOT, Scanner, adapt_form, digest, extract_forms,
                         json_data, pinned_file, read_recipe, repository_file)
from sorted_tree_adaptations import NAMES, CLASSES, adapt
from tree_node_registration import expand

RUNTIME = 'src/main/cljs/cljs/core.cljs'
GROUPS = {
    'error-constructors': '''
        runtime:instance?:1099 runtime:ExceptionInfo:11767 runtime:ex-info:11796
        runtime:ex-message:11810 runtime:ex-cause:11817 anonymous:ExceptionInfo-prototype:11785
        macro:instance?:1025 macro:resolve-var:1320
    '''.split(),
    'record-macro-foundations': '''
        macro:exists?:1000 macro:reify:1355 macro:prepare-protocol-masks:1710
        macro:annotate-specs:1732 macro:dt->et:1737 macro:collect-protocols:1754
        macro:build-positional-factory:1760 macro:validate-fields:1771 macro:deftype:1778
        macro:emit-defrecord:1853 macro:build-map-factory:1960 macro:defrecord:1972
    '''.split(),
    'sorted-comparator-prerequisites': '''
        runtime:ci-reduce:1545 runtime:compare-symbols:1115 runtime:compare-keywords:3462
    '''.split(),
    'sorted-tree-nodes': '''
        runtime:balance-left:8404 runtime:balance-right:8429 runtime:balance-left-del:8451
        runtime:balance-right-del:8470 runtime:tree-map-kv-reduce:8489 runtime:BlackNode:8502
        runtime:RedNode:8627
        macro:caching-hash:1284 macro:es6-iterable:2959 macro:extend-protocol:211
        macro:extend-type:1668 macro:deftype:1778 macro:str_:852 macro:..:136 macro:case:2405
        BlackNode-es6-iterable:8625 RedNode-es6-iterable:8789 full-IComparable:10813
        full-IPrintWithWriter:10692
    '''.split(),
    'sorted-tree-collections': '''
        runtime:StringIter:4205 runtime:string-iter:4214 runtime:ArrayIter:4217
        runtime:array-iter:4226 runtime:INIT:4229 runtime:START:4230 runtime:SeqIter:4232
        runtime:seq-iter:4250 runtime:nil-iter:4198 runtime:iter:4253 runtime:ES6Iterator:1360
        runtime:es6-iterator:1369 runtime:ES6EntriesIterator:6619 runtime:es6-entries-iterator:6628
        runtime:ES6SetEntriesIterator:6631 runtime:es6-set-entries-iterator:6640
        runtime:tree-map-seq-push:8321 runtime:PersistentTreeMapSeq:8328
        runtime:create-tree-map-seq:8399 runtime:tree-map-add:8791 runtime:tree-map-append:8810
        runtime:tree-map-remove:8867 runtime:tree-map-replace:8889 runtime:ValSeq:9186
        runtime:vals:9254 runtime:PersistentTreeMap:8898 runtime:PersistentTreeSet:9482
        runtime:sorted-map:9088 runtime:sorted-map-by:9097 runtime:sorted-set:9618
        runtime:sorted-set-by:9623 runtime:take-while:9803 runtime:mk-bound-fn:9822
        runtime:subseq:9828 runtime:rsubseq:9843
        macro:doseq:2579 macro:caching-hash:1284 macro:es6-iterable:2959 macro:lazy-seq:2285
        macro:when-let:412 macro:when-not:427 macro:deftype:1778 macro:let:772 macro:fn:269
        macro:defn:3364 macro:defn-:333 macro:str_:852 macro:array:2635 macro:nil?:923
        macro:identical?:1022
        TreeMapSeq-es6-iterable:8397 TreeMap-EMPTY:9049 TreeMap-es6-iterable:9051
        ValSeq-es6-iterable:9252 TreeSet-EMPTY:9582 TreeSet-es6-iterable:9585
        full-IPrintWithWriter:10692
    '''.split(),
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
    if group == 'record-macro-foundations':
        notice = repository_file(ROOT, f'{folder}/NOTICE').read_text()
        if PIN not in notice or 'Eclipse Public License 1.0' not in notice or 'Rich Hickey' not in notice:
            raise ValueError('missing record macro notice')
    else:
        notice = repository_file(ROOT, f'{folder}/NOTICE').read_text().rstrip('\n')
        if notice != source(RUNTIME).decode().split('\n\n')[0]:
            raise ValueError(f'{group}: wrong copyright notice')
    entries = ledger['forms'] + ledger.get('macros', []) + ledger.get('anonymous-parents', [])
    identities = [row['id'] if 'id' in row and not row['id'].startswith('anonymous:')
                  else f"{row.get('id', row.get('label'))}:{row['line']}" for row in entries]
    if identities != GROUPS[group] or len({row['retained'] for row in entries}) != len(entries):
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


def macro_host_source():
    """Installation and artifact hashing live in separate Rust modules."""
    base = ROOT / 'crates/suss-compile/src/portable/macros'
    host = (base / 'host.rs').read_text()
    if not re.search(r'^mod\s+expansion_host\s*;', host, re.M):
        raise ValueError('compiled macro expansion host module missing')
    return host + '\n' + (base / 'host/expansion_host.rs').read_text()


def verify_factory_adaptations(provenance=None, host_source=None):
    """Check compiled helper identities and wiring, never claim execution."""
    if provenance is None:
        provenance = json.loads((ROOT / 'docs/compatibility/record-macro-foundations/factory-adaptations.json').read_text())
    if provenance['schema'] != 1 or provenance['upstream'] != PIN or provenance['license'] != 'EPL-1.0':
        raise ValueError('factory adaptation pin/license/schema mismatch')
    if provenance['source'] != 'docs/compatibility/record-macro-foundations/factories.sus':
        raise ValueError('wrong factory adaptation source')
    raw = repository_file(ROOT, provenance['source']).read_bytes()
    if provenance['compiled-source-sha256'] != digest(raw):
        raise ValueError('stale factory adaptation hash')
    adapted = extract_forms(raw.decode(), 'macro', provenance['source'])
    expected = ['macro:build-positional-factory:1760', 'macro:build-map-factory:1960']
    entries = provenance['forms']
    if [entry['id'] for entry in entries] != expected:
        raise ValueError('closed factory adaptation identities/order mismatch')
    helpers = provenance.get('helper-declarations', [])
    helper_names = ['factory-join3', 'template-sequence', 'template-constant-0', 'template-constant-1', 'template-constant-2']
    if [entry['name'] for entry in helpers] != helper_names:
        raise ValueError('closed factory helper identities/order mismatch')
    actual_helpers = [form for form in adapted.values()
                      if form['name'] not in ['build-positional-factory', 'build-map-factory']]
    if len(adapted) != 7 or [form['name'] for form in actual_helpers] != helper_names:
        raise ValueError('closed factory declaration set mismatch')
    for entry, form in zip(helpers, actual_helpers):
        if entry['sha256'] != digest(form['form'].encode()):
            raise ValueError('stale factory helper declaration hash')
    originals = extract_forms(pinned_file(ROOT, 'src/main/clojure/cljs/core.cljc').decode(), 'macro', 'src/main/clojure/cljs/core.cljc')
    for entry in entries:
        original = originals[entry['id']]
        if entry['original-sha256'] != digest(original['form'].encode()):
            raise ValueError('stale factory original hash')
        retained = repository_file(ROOT, entry['original']).read_bytes()
        if retained != (original['form'] + '\n').encode():
            raise ValueError('factory whole original retention mismatch')
        candidates = [form for form in adapted.values() if form['name'] == original['name']]
        if len(candidates) != 1 or entry['adapted-declaration-sha256'] != digest(candidates[0]['form'].encode()):
            raise ValueError('stale adapted factory declaration hash')
    if host_source is None:
        host_source = macro_host_source()
    host_source = re.sub(r'\s+', '', host_source)
    if not re.search(r'macros\.session\.eval_privileged\(crate::portable_record_factories::SOURCE\)\?', host_source):
        raise ValueError('compiled factory bootstrap installation missing')
    if not re.search(r'"record-factory-source".*?sha256\(crate::portable_record_factories::SOURCE\.as_bytes\(\)\)', host_source, re.S):
        raise ValueError('compiled factory artifact dependency missing')
    return 2

def verify_label_adaptations(provenance=None, host_source=None, source_bytes=None):
    if provenance is None:
        provenance = json.loads((ROOT / 'docs/compatibility/record-macro-foundations/label-adaptations.json').read_text())
    if provenance['schema'] != 1 or provenance['upstream'] != PIN or provenance['license'] != 'EPL-1.0':
        raise ValueError('record label adaptation pin/license/schema mismatch')
    if provenance['source'] != 'docs/compatibility/record-macro-foundations/label.sus':
        raise ValueError('wrong label adaptation source')
    raw = repository_file(ROOT, provenance['source']).read_bytes() if source_bytes is None else source_bytes
    if provenance['compiled-source-sha256'] != digest(raw):
        raise ValueError('stale label adaptation hash')
    expected = ['core-CHAR_MAP-377.cljs', 'analyzer-js-reserved-190.cljc', 'compiler-munge-reserved-108.cljc', 'compiler-munge-114.cljc']
    prefix = 'docs/compatibility/record-analyzer-context/'
    if [entry['path'] for entry in provenance['originals']] != [prefix + name for name in expected]:
        raise ValueError('closed record label input identities/order mismatch')
    for entry in provenance['originals']:
        if digest(repository_file(ROOT, entry['path']).read_bytes()) != entry['sha256']:
            raise ValueError('stale retained record label input hash')
    declarations = provenance.get('declarations', [])
    declaration_names = ['ns:suss.internal.record-label', 'label-join3', 'label-join4',
                         'char-map', 'reserved', 'reserved-word?', 'munge-unit',
                         'replace-dots', 'replace-division', 'mark-reserved', 'type-label']
    if not isinstance(declarations, list) or [entry.get('name') for entry in declarations] != declaration_names:
        raise ValueError('closed record label declaration identities/order mismatch')
    source_text = raw.decode()
    top_forms = Scanner(source_text).all()
    if len(top_forms) != len(declaration_names):
        raise ValueError('record label top-level form count mismatch')
    namespace_form = source_text[top_forms[0].start:top_forms[0].end] if top_forms else ''
    adapted = list(extract_forms(source_text, 'macro', provenance['source']).values())
    if [form['name'] for form in adapted] != declaration_names[1:]:
        raise ValueError('record label source declaration set/order mismatch')
    scanned_forms = [source_text[form.start:form.end] for form in top_forms]
    declaration_forms = [namespace_form] + [form['form'] for form in adapted]
    if scanned_forms != declaration_forms:
        raise ValueError('record label top-level forms must exactly match the closed declaration list')
    if len(set(entry['name'] for entry in declarations)) != len(declarations):
        raise ValueError('duplicate record label declaration identity')
    for entry, form in zip(declarations, declaration_forms):
        if entry.get('sha256') != digest(form.encode()):
            raise ValueError('stale record label declaration hash')
    if host_source is None:
        host_source = macro_host_source()
    host_source = re.sub(r'\s+', '', host_source)
    if 'macros.session.eval_privileged(crate::portable_record_label::SOURCE)?;' not in host_source:
        raise ValueError('record label bootstrap installation missing')
    if not re.search(r'"record-label-source".*?sha256\(crate::portable_record_label::SOURCE\.as_bytes\(\)\)', host_source, re.S):
        raise ValueError('record label artifact dependency missing')
    return 4


def verify_named_property_abi_adaptation(provenance=None, source_bytes=None):
    """Pin the complete ASCII guard and reserved dispatch, not runtime execution."""
    path = 'docs/compatibility/record-macro-foundations/abi-adaptations.json'
    if provenance is None:
        provenance = json.loads((ROOT / path).read_text())
    expected_path = 'crates/suss-compile/src/runtime_abi/named_properties/names.rs'
    if (provenance.get('schema'), provenance.get('source'), provenance.get('license')) != (
            1, expected_path, 'MIT OR Apache-2.0'):
        raise ValueError('named-property ABI adaptation identity/license mismatch')
    if provenance.get('upstream') != PIN:
        raise ValueError('named-property ABI upstream mismatch')
    expected_whitelist = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_$'
    if provenance.get('allowed-ascii') != expected_whitelist:
        raise ValueError('named-property ABI ASCII whitelist mismatch')
    if provenance.get('algorithm') != 'ascii-masks-lowercase-fastpath-reserved-dispatch':
        raise ValueError('named-property ABI algorithm mismatch')
    anchor = '    // Named instance access must not mistake raw source names for munged fields.\n'
    boundary = '    field_supported\n'
    if provenance.get('guard-location') != anchor.strip()[3:]:
        raise ValueError('named-property ABI guard location mismatch')
    # Check the guard in isolation, including setup,
    # all instructions, whitelist construction, reserved names and registration.
    # Keep exact bytes (including comments identifying the pinned upstream).
    expected_guard_hash = 'ec886b0035457d311d74ccd31190a2c86e37f756833920e6a0e4090fa08077b5'
    if provenance.get('guard-sha256') != expected_guard_hash:
        raise ValueError('named-property ABI guard identity mismatch')
    raw = repository_file(ROOT, expected_path).read_bytes() if source_bytes is None else source_bytes
    first, last = anchor.encode(), boundary.encode()
    if raw.count(first) != 1 or raw.count(last) != 1:
        raise ValueError('named-property ABI guard boundaries must occur exactly once')
    start, end = raw.index(first), raw.index(last)
    if end <= start or digest(raw[start:end]) != expected_guard_hash:
        raise ValueError('named-property ABI complete guard differs from its recorded algorithm')
    return 1


def verify_public_adaptations(provenance=None):
    """Bind integrated helper bytes to retained licensed originals."""
    if provenance is None:
        provenance = json.loads((ROOT / 'docs/compatibility/record-macro-foundations/public-adaptations.json').read_text())
    if (provenance['schema'], provenance['upstream'], provenance['license']) != (1, PIN, 'EPL-1.0'):
        raise ValueError('public adaptation pin/license/schema mismatch')
    expected = ['docs/compatibility/record-macro-foundations/' + name + '.sus'
                for name in ['protocol-facts', 'emitter', 'public', 'public-macro']]
    if [entry['path'] for entry in provenance['sources']] != expected:
        raise ValueError('closed public helper source identities/order mismatch')
    for entry in provenance['sources']:
        if digest(repository_file(ROOT, entry['path']).read_bytes()) != entry['sha256']:
            raise ValueError('stale public helper source hash')
    expected_inputs = ['docs/compatibility/record-macro-foundations/' + name + '.cljc'
                       for name in ['collect-protocols', 'prepare-protocol-masks', 'annotate-specs',
                                    'dt-to-et', 'emit-defrecord', 'validate-fields', 'defrecord']]
    if [entry['path'] for entry in provenance['retained-inputs']] != expected_inputs:
        raise ValueError('closed public retained input identities/order mismatch')
    for entry in provenance['retained-inputs']:
        if digest(repository_file(ROOT, entry['path']).read_bytes()) != entry['sha256']:
            raise ValueError('stale public retained input hash')
    return 4


def verify_when_let():
    directory = ROOT / 'docs/compatibility/when-let'
    record = read('docs/compatibility/when-let/provenance.json')
    if record['upstream'] != PIN or record['license'] != 'EPL-1.0':
        raise ValueError('wrong when-let pin or license')
    for source in record['sources']:
        raw = pinned_file(ROOT, source['path'])
        assert digest(raw) == source['source_sha256'], source['path']
        text = raw.decode()
        scanner = Scanner(text)
        scanner.pos = sum(len(line) for line in text.splitlines(True)[:source['start_line'] - 1])
        form = scanner.read()
        extracted = text[form.start:form.end]
        assert text.count('\n', 0, form.end) + 1 == source['end_line']
        assert digest(extracted.encode()) == source['form_sha256']
        retained = (directory / source['retained']).read_bytes()
        assert retained == (extracted + '\n').encode()
        assert digest(retained) == source['retained_sha256']
    adapted = (directory / 'adapted.sus').read_text()
    assert digest(adapted.encode()) == record['adapted_sha256']
    original = (directory / 'upstream-when-let.cljc').read_text()
    patch = ''.join(difflib.unified_diff(original.splitlines(True), adapted.splitlines(True),
                                       fromfile='upstream-when-let.cljc', tofile='adapted.sus'))
    assert (directory / 'when-let.patch').read_text() == patch
    assert digest(patch.encode()) == record['patch_sha256']
    for path, expected in record['files'].items():
        if path.startswith(('scripts/', 'crates/')):
            raise ValueError(f'unexpected development file in provenance: {path}')
        assert digest(repository_file(ROOT, path).read_bytes()) == expected, path
    for path, expected in record['oracle_files'].items():
        assert digest(repository_file(directory, path).read_bytes()) == expected, path
    for path, expected in record['direct_let_oracle_files'].items():
        assert digest(repository_file(directory, path).read_bytes()) == expected, path
    assert (directory / 'epl-v10.html').read_bytes() == (ROOT / 'runtime/core-import/epl-v10.html').read_bytes()
    oracle = directory / 'oracle'
    for kind in ['run', 'validation']:
        assert (oracle / f'{kind}1-observations.json').read_bytes() == (oracle / f'{kind}2-observations.json').read_bytes()
        for number in [1, 2]:
            receipt = json.loads((oracle / f'{kind}{number}-receipt.json').read_text())
            assert receipt['source_unchanged']
            assert len(receipt['steps']) == 2
            assert all(step['exit'] == 0 for step in receipt['steps'])
    positive = read('tests/oracle/when-let-cases.json')['cases'][0]
    if positive['source'] != '(do ' + (oracle / 'guest.cljs').read_text().strip() + ')':
        raise ValueError('changed when-let guest source')
    direct = directory / 'direct-let-oracle'
    direct_inputs = json.loads((direct / 'inputs.json').read_text())
    fixture = direct_inputs['native_fixture']
    guests = re.findall(r'eval_with_macros\(r#"(.*?)"#, &mut macros\)',
                        (ROOT / fixture).read_text(), re.S)
    assert len(guests) == 2
    for index, guest in enumerate(guests, 1):
        path = f'guest{index}.cljs'
        assert (direct / path).read_text() == guest
        assert digest(guest.encode()) == direct_inputs['guests'][path]
    expected = json.loads((direct / 'expected.json').read_text())
    assert expected['schema'] == 1 and expected['upstream'] == record['upstream']
    for number in [1, 2]:
        receipt = json.loads((direct / f'run{number}-receipt.json').read_text())
        assert receipt['source_unchanged'] and len(receipt['steps']) == 2
        assert all(step['exit'] == 0 for step in receipt['steps'])
        assert json.loads((direct / f'run{number}-observations.json').read_text()) == expected

def verify_defn():
    entry = read('docs/compatibility/compiled-defn-provenance.json')
    raw = source(entry['upstream-source'].removeprefix('clojurescript/'))
    start, end = entry['upstream-lines']
    region = b''.join(raw.splitlines(True)[start - 1:end])
    if (entry['upstream-commit'] != PIN or entry['license'] != 'EPL-1.0'
            or digest(raw) != entry['source-file-sha256']
            or digest(region) != entry['upstream-range-sha256']
            or digest(repository_file(ROOT, entry['adapted-source']).read_bytes()) != entry['adapted-file-sha256']):
        raise ValueError('defn source or adaptation mismatch')


PROVENANCE = 'docs/compatibility/sequence-loader-provenance.json'


def verify_payload(record, source, loader):
    exact(record, 'schema upstream-commit source-file-sha256 loader statements', 'sequence provenance')
    if record['schema'] != 1 or record['upstream-commit'] != PIN:
        raise ValueError('unsupported sequence provenance pin/schema')
    if hashlib.sha256(source.encode()).hexdigest() != record['source-file-sha256']:
        raise ValueError('sequence source-file hash mismatch')
    original = {}
    for form in Scanner(source).all():
        bounds = (source.count('\n', 0, form.start) + 1,
                  source.count('\n', 0, form.end) + 1)
        original[bounds] = source[form.start:form.end]
    expected = []
    for statement in record['statements']:
        required = 'source line end-line sha256'
        exact(statement, required + (' patch patch-sha256' if 'patch' in statement else ''), 'sequence statement')
        if statement['source'] != 'clojurescript/src/main/cljs/cljs/core.cljs':
            raise ValueError('unexpected sequence source')
        text = original.get((statement['line'], statement['end-line']))
        if text is None or hashlib.sha256(text.encode()).hexdigest() != statement['sha256']:
            raise ValueError('sequence statement is not a complete matching source form')
        if 'patch' in statement:
            patch_bytes = repository_file(ROOT, statement['patch']).read_bytes()
            if hashlib.sha256(patch_bytes).hexdigest() != statement['patch-sha256']:
                raise ValueError('sequence setup patch file hash mismatch')
            patch = json_data(patch_bytes)
            exact(patch, 'schema source-sha256 replacement rationale', 'sequence setup patch')
            if type(patch['schema']) is not int or patch['schema'] != 1:
                raise ValueError('unsupported sequence setup patch schema')
            if patch['source-sha256'] != statement['sha256']:
                raise ValueError('sequence setup patch source hash is stale')
            if not isinstance(patch['rationale'], str) or not patch['rationale'].strip():
                raise ValueError('sequence setup patch rationale is required')
            replacement = patch['replacement']
            if not isinstance(replacement, str):
                raise ValueError('sequence setup replacement must be source text')
            forms = Scanner(replacement).all()
            # Standalone adaptations preserve the form head and target; named
            # declarations are instead checked by core_import.adapt_form.
            originals = Scanner(text).all()
            original_target = [text[x.start:x.end] for x in originals[0].children[:2]]
            # Exact pinned compiler property munging for canonical collection roots.
            # No other target rewriting is permitted by the loader verifier.
            if original_target == ['set!', '(.-EMPTY-NODE PersistentVector)']:
                original_target[1] = '(.-EMPTY_NODE PersistentVector)'
            if original_target == ['set!', '(.-HASHMAP-THRESHOLD PersistentArrayMap)']:
                original_target[1] = '(.-HASHMAP_THRESHOLD PersistentArrayMap)'
            if original_target == ['extend-protocol', 'IComparable']:
                from tree_node_registration import expand
                if replacement != expand(text):
                    raise ValueError('IComparable requires all seven ordered complete adapted stanzas')
            elif original_target == ['extend-protocol', 'IPrintWithWriter']:
                # Bootstrap expansion may install the stanzas whose source types
                # are loaded. Preserve their order, targets and exact methods;
                # never accept invented types, rewritten bodies or duplicate
                # dispatch entries through this expansion path.
                upstream = originals[0].children
                stanzas = [(text[t.start:t.end], text[m.start:m.end])
                           for t, m in zip(upstream[2::2], upstream[3::2])]
                if (len(forms) != 1 or forms[0].kind != 'list'
                        or len(forms[0].children) < 2
                        or replacement[forms[0].children[0].start:forms[0].children[0].end] != 'do'
                        ):
                    raise ValueError('printer extension requires ordered exact source stanzas')
                previous = -1
                for extension in forms[0].children[1:]:
                    children = extension.children
                    if (extension.kind != 'list' or len(children) != 4
                            or replacement[children[0].start:children[0].end] != 'extend-type'
                            or replacement[children[2].start:children[2].end] != 'IPrintWithWriter'):
                        raise ValueError('printer extension requires ordered exact source stanzas')
                    stanza = (replacement[children[1].start:children[1].end],
                              replacement[children[3].start:children[3].end])
                    if stanza not in stanzas or stanzas.index(stanza) <= previous:
                        raise ValueError('printer extension requires ordered exact source stanzas')
                    previous = stanzas.index(stanza)
            elif (len(forms) != 1 or forms[0].kind != 'list'
                    or len(forms[0].children) < 2
                    or [replacement[x.start:x.end] for x in forms[0].children[:2]]
                    != original_target):
                raise ValueError('sequence setup patch must preserve one complete form and target')
            text = replacement
        expected.append(text)
    actual = [loader[form.start:form.end] for form in Scanner(loader).all()]
    if actual != expected:
        raise ValueError('sequence loader differs from retained standalone forms')
    notice = source.split('\n\n', 1)[0]
    if 'Copyright' not in notice or 'Eclipse Public License' not in notice or not loader.startswith(notice + '\n'):
        raise ValueError('sequence loader must retain complete upstream notice')


def verify_sequence():
    record = json_data((ROOT / PROVENANCE).read_bytes())
    source = pinned_file(ROOT, 'src/main/cljs/cljs/core.cljs').decode()
    loader = repository_file(ROOT, record['loader']).read_text()
    verify_payload(record, source, loader)
    return len(record['statements'])


DOCUMENT = 'docs/compatibility/bitwise-primitives.json'
SOURCE = 'clojurescript/src/main/cljs/cljs/core.cljs'


def verify_bitwise(document, source):
    exact(document, 'schema upstream source source-file-sha256 conditional-imul', 'bitwise provenance')
    if type(document['schema']) is not int or document['schema'] != 1:
        raise ValueError('invalid bitwise provenance schema')
    if document['upstream'] != PIN or document['source'] != SOURCE:
        raise ValueError('incorrect bitwise provenance pin/source')
    if document['source-file-sha256'] != digest(source):
        raise ValueError('stale bitwise source file hash')
    region = exact(document['conditional-imul'],
                   'line end-line source-region-sha256 adaptation rationale', 'conditional imul')
    start, end = region['line'], region['end-line']
    lines = source.splitlines(keepends=True)
    if type(start) is not int or type(end) is not int or not 1 <= start <= end <= len(lines):
        raise ValueError('invalid conditional imul line range')
    raw = b''.join(lines[start - 1:end])
    if digest(raw) != region['source-region-sha256']:
        raise ValueError('stale conditional imul region hash')
    text = raw.decode('utf-8')
    forms = Scanner(text).all()
    if (len(forms) != 1 or forms[0].start != 0 or forms[0].end != len(text.rstrip())
            or forms[0].kind != 'list' or forms[0].children[0].text != 'if'):
        raise ValueError('conditional imul region must contain exactly the complete if form')
    conditional = forms[0]
    if (len(conditional.children) != 4
            or any(branch.kind != 'list' or len(branch.children) != 4
                   or bare(branch.children[0]).text != 'defn'
                   or bare(branch.children[1]).text != 'imul'
                   or branch.children[2].kind != 'vector'
                   or [item.text for item in branch.children[2].children] != ['a', 'b']
                   for branch in conditional.children[2:])):
        raise ValueError('conditional region must define both pinned imul branches')
    if region['adaptation'] != 'crates/suss-compile/src/runtime_abi/bitwise.rs':
        raise ValueError('incorrect conditional imul adaptation')
    if not isinstance(region['rationale'], str) or not region['rationale'].strip():
        raise ValueError('missing conditional imul rationale')


def check_bitwise(root=ROOT):
    document = json_data(repository_file(root, DOCUMENT).read_text())
    source = pinned_file(root, SOURCE.removeprefix('clojurescript/'))
    verify_bitwise(document, source)
    repository_file(root, document['conditional-imul']['adaptation']).read_bytes()
    return document, source


TRANSDUCERS = 'docs/compatibility/transducers'
TRANSDUCER_IDS = ['runtime:Many:4262', 'runtime:NONE:4274', 'runtime:Single:4276',
       'runtime:Empty:4295', 'runtime:EMPTY:4306', 'runtime:MultiIterator:4308',
       'runtime:chunkIteratorSeq:4324', 'runtime:TransformerIterator:4335',
       'runtime:transformer-iterator:4374', 'runtime:sequence:4394',
       'runtime:Eduction:11023', 'runtime:eduction:11053',
       'runtime:completing:2695', 'runtime:butlast:9673']


def verify_retention(ledger, originals, files):
    if ledger['upstream'] != PIN or ledger['license'] != 'EPL-1.0':
        raise ValueError('pin/license mismatch')
    entries = ledger['forms']
    if [entry['id'] for entry in entries] != TRANSDUCER_IDS:
        raise ValueError('whole declaration identities/order mismatch')
    names = [entry['retained'].casefold() for entry in entries]
    if len(set(names)) != len(names):
        raise ValueError('retained paths collide on a case-insensitive filesystem')
    for entry in entries:
        original = originals[entry['id']]
        raw = files[entry['retained']]
        if entry['sha256'] != digest(original['form'].encode()):
            raise ValueError('stale original declaration hash')
        if raw != (original['form'] + '\n').encode():
            raise ValueError('whole original retention mismatch')
        if entry['retained-file-sha256'] != digest(raw):
            raise ValueError('stale retained file hash')


def verify_transducers():
    ledger = json.loads(repository_file(ROOT, TRANSDUCERS + '/provenance.json').read_text())
    raw = pinned_file(ROOT, 'src/main/cljs/cljs/core.cljs')
    if ledger['source-file-sha256'] != digest(raw):
        raise ValueError('stale pinned source file hash')
    originals = extract_forms(raw.decode(), 'runtime', ledger['source'])
    files = {entry['retained']: repository_file(ROOT, TRANSDUCERS + '/' + entry['retained']).read_bytes()
             for entry in ledger['forms']}
    verify_retention(ledger, originals, files)
    recipe = read_recipe(ROOT)
    selections = {entry['id']: entry for entry in recipe['forms']}
    paths = []
    for entry in ledger['forms']:
        selection = selections[entry['id']]
        if selection['source-sha256'] != entry['sha256']:
            raise ValueError('selection does not bind retained original')
        paths.append(selection['patch'].casefold())
        patch = json.loads(repository_file(ROOT, selection['patch']).read_text())
        adapt_form(originals[entry['id']]['form'], entry['name'], patch)
    if len(set(paths)) != len(paths):
        raise ValueError('adaptation paths collide on a case-insensitive filesystem')
    # Retain the complete helper dependencies independently of the iterator graph.
    for name, line in [('constantly', 4464), ('int-array', 3840), ('object-array', 3906)]:
        identity = f'runtime:{name}:{line}'
        original = originals[identity]
        retained = repository_file(ROOT, f'{TRANSDUCERS}/dependency-{line}-{name}.cljs').read_bytes()
        if retained != (original['form'] + '\n').encode():
            raise ValueError(f'whole dependency retention mismatch: {identity}')
        selection = selections[identity]
        if selection['source-sha256'] != digest(original['form'].encode()):
            raise ValueError(f'stale dependency source hash: {identity}')
        patch = json.loads(repository_file(ROOT, selection['patch']).read_text())
        adapt_form(original['form'], name, patch)
    # The public macro must retain its complete source independently of runtime forms.
    lazy = json.loads(repository_file(ROOT, TRANSDUCERS + '/lazy-seq-provenance.json').read_text())
    if lazy['upstream'] != PIN or lazy['license'] != 'EPL-1.0':
        raise ValueError('lazy-seq pin/license mismatch')
    macro_source = pinned_file(ROOT, 'src/main/clojure/cljs/core.cljc').decode()
    macro = extract_forms(macro_source, 'macro', lazy['source'])['macro:lazy-seq:2285']['form']
    if lazy['source-form-sha256'] != digest(macro.encode()):
        raise ValueError('stale lazy-seq original form hash')
    retained = repository_file(ROOT, TRANSDUCERS + '/' + lazy['retained']).read_bytes()
    adapted = repository_file(ROOT, TRANSDUCERS + '/' + lazy['adapted']).read_bytes()
    if retained != (macro + '\n').encode() or lazy['original-sha256'] != digest(retained):
        raise ValueError('whole lazy-seq retention mismatch')
    # The head, and the thunk Clojure's lazy-seq writes as ^{:once true} fn* (#660).
    if adapted != retained.replace(b'(core/defmacro lazy-seq', b'(defmacro lazy-seq', 1).replace(
            b'(fn [] ~@body)', b'(^{:once true} fn* [] ~@body)', 1):
        raise ValueError('lazy-seq adaptation changes more than declaration head and once thunk')
    if lazy['adapted-sha256'] != digest(adapted):
        raise ValueError('stale lazy-seq adaptation hash')
    return 14


PARAMETERS = 'function-parameters'
PARAMETERS_FORMS = {'src/main/clojure/cljs/core.cljc': lambda name, line: name in {'maybe-destructured', 'fn', 'destructure', 'let', 'when-let'}}
ANALYZER = 'record-analyzer-context'
ANALYZER_FORMS = {
        'src/main/clojure/cljs/core.cljc': lambda name, line: 1444 <= line <= 1708 or name in {'fast-path-protocols', 'fast-path-protocol-partitions-count'},
        'src/main/clojure/cljs/analyzer.cljc': lambda name, line: name in {'resolve-var', 'resolve-existing-var', 'elide-reader-meta', 'parse-type', 'js-reserved'},
        'src/main/clojure/cljs/compiler.cljc': lambda name, line: name in {'munge', 'munge-reserved', 'shadow-depth', 'hash-scope', 'fn-self-name', 'get-first-ns-segment', 'find-ns-starts-with'},
        'src/main/cljs/cljs/core.cljs': lambda name, line: name in {'CHAR_MAP', 'munge-str', 'nil-iter', 'gensym', 'gensym_counter'},
    }


@cache
def expected_forms(group):
    predicates = {PARAMETERS: PARAMETERS_FORMS, ANALYZER: ANALYZER_FORMS}[group]
    result = []
    for path, predicate in predicates.items():
        source = pinned_file(ROOT, path).decode()
        for top in Scanner(source).all():
            for kind, name, form, context in reader_declarations(top):
                line = source.count('\n', 0, form.start) + 1
                if predicate(name, line):
                    result.append((path, kind, name, form, list(context), source))
            text = source[top.start:top.end]
            if group == ANALYZER and text.startswith(('(core/defmethod extend-prefix', '(defmethod emit* :defrecord')):
                result.append((path, 'defmethod', 'anonymous source stanza', top, [], source))
    return result

def verify_dependencies(group, provenance=None):
    directory = ROOT / 'docs/compatibility' / group
    count = 5 if group == PARAMETERS else 46
    if provenance is None:
        provenance = json.loads((directory / 'provenance.json').read_text())
    if provenance['schema'] != 1 or provenance['upstream'] != PIN or provenance['license'] != 'EPL-1.0':
        raise ValueError('schema/pin/license mismatch')
    expected = expected_forms(group)
    entries = provenance['forms']
    if len(entries) != count or len(expected) != count:
        raise ValueError('closed dependency inventory mismatch')
    retained_paths = set()
    for entry, (path, kind, name, form, context, source) in zip(entries, expected):
        text = source[form.start:form.end]
        identity = ('clojurescript/' + path, kind, name, source.count('\n', 0, form.start) + 1, source.count('\n', 0, form.end) + 1, context)
        actual = tuple(entry[key] for key in ('source', 'kind', 'name', 'line', 'end-line', 'reader-context'))
        if actual != identity:
            raise ValueError('ordered whole-declaration identity mismatch')
        retained = ROOT / entry['retained']
        if retained.parent != directory or retained in retained_paths:
            raise ValueError('invalid or duplicate retained path')
        retained_paths.add(retained)
        raw = retained.read_bytes()
        if raw != (text + '\n').encode() or entry['sha256'] != digest(text.encode()) or entry['retained-file-sha256'] != digest(raw):
            raise ValueError('whole source retention/hash mismatch')
        if entry['status'] != 'whole source retained; compilation/execution not established':
            raise ValueError('unsupported execution status')
    expected_notice = (ROOT / 'clojurescript/src/main/clojure/cljs/core.cljc').read_text().split('\n\n')[0] + '\n'
    if (directory / 'NOTICE').read_text() != expected_notice:
        raise ValueError('upstream notice mismatch')
    return len(entries)


GRAPH_IDS = ('runtime:comp:4468', 'runtime:partial:4497', 'runtime:juxt:10251',
       'runtime:merge:9265', 'runtime:merge-with:9273', 'runtime:update:5557',
       'runtime:select-keys:9289', 'runtime:zipmap:9690',
       'runtime:gensym_counter:10903', 'runtime:gensym:10907')


def adapt_graph(raw, name):
    if name == 'gensym_counter':
        return raw
    tree = Scanner(raw).all()[0]
    nodes = tree.children
    if nodes[0].text != 'defn' or nodes[1].text != name or nodes[2].kind != 'string':
        raise ValueError('whole declaration shape')
    body = raw[nodes[3].start:tree.end - 1]
    if name == 'merge':
        shorthand = '#(conj (or %1 {}) %2)'
        if body.count(shorthand) != 1: raise ValueError('exact merge shorthand')
        body = body.replace(shorthand, '(fn* [%1 %2] (conj (or %1 {}) %2))')
    if name == 'juxt':
        for expression in ('(%2)', '(%2 x)', '(%2 x y)', '(%2 x y z)', '(apply %2 x y z args)'):
            shorthand = '#(conj %1 ' + expression + ')'
            if body.count(shorthand) != 1: raise ValueError('exact juxt shorthand')
            body = body.replace(shorthand, '(fn* [%1 %2] (conj %1 ' + expression + '))')
    if name == 'select-keys':
        # As in JVM Clojure, find returns the stored entry even when a
        # sorted map considers two distinct keys equivalent.
        lookup = '(get map key ::not-found)'
        insert = '(if (not= entry ::not-found)\n             (assoc ret key entry)'
        if body.count(lookup) != 1 or body.count(insert) != 1:
            raise ValueError('expected select-keys lookup and insertion')
        body = body.replace(lookup, '''(cond
                      (nil? map) nil
                      (associative? map) (find map key)
                      :else (throw (suss.bootstrap/error "Expected an associative collection")))''')
        body = body.replace(insert, '(if entry\n             (conj ret entry)')
    if name == 'gensym':
        if body.count('(nil? gensym_counter)') != 1: raise ValueError('exact nil macro guard')
        body = body.replace('(nil? gensym_counter)', '(suss.bootstrap/nil? gensym_counter)')
    return '(def ' + name + '\n  ' + raw[nodes[2].start:nodes[2].end] + '\n  (fn ' + body + '))'


PARAMETER_IDS = ('runtime:LITE_MODE:56', 'runtime:to-array:3819',
       'runtime:--destructure-map:4154', 'runtime:reverse:3367',
       'runtime:vector:5959', 'runtime:some:4430')


def adapt_parameter(raw, name):
    tree = Scanner(raw).all()[0]
    nodes = tree.children
    if name == 'LITE_MODE':
        if nodes[0].text != 'goog-define': raise ValueError('complete define shape')
        return raw[:nodes[0].start] + 'def' + raw[nodes[0].end:]
    if nodes[0].text != 'defn': raise ValueError('whole function declaration')
    doc = nodes[2].kind == 'string'
    body = raw[nodes[3 if doc else 2].start:tree.end-1]
    if name == 'to-array':
        if body.count('(nil? s)') != 1 or body.count('(. ary push (first s))') != 1: raise ValueError('exact primitive macro/dot sites')
        # Suss arrays don't grow (#425): count the seq, then fill the array.
        body = (body.replace('(nil? s)', '(suss.bootstrap/nil? s)')
                .replace('(let [ary (array)]\n    (loop [s (seq coll)]', '(let [s (seq coll) ary (make-array (count s))]\n    (loop [s s i 0]')
                .replace('(. ary push (first s))\n            (recur (next s)))', '(aset ary i (first s))\n            (recur (next s) (inc i)))'))
    if name == 'vector':
        # Only an object array's arguments are copied directly (#336, #425):
        # a primitive array or a string takes the vec path.
        before = '(if (and (instance? IndexedSeq args) (zero? (.-i args)))'
        after = '(if (and (instance? IndexedSeq args) (zero? (.-i args))\n           (suss.bootstrap/object-array? (.-arr args)))'
        if body.count(before) != 1: raise ValueError('exact IndexedSeq reuse site')
        body = body.replace(before, after)
        clone = '(.fromArray PersistentVector (.-arr args) (not (array? (.-arr args))))'
        if body.count(clone) != 1: raise ValueError('exact fromArray clone site')
        body = body.replace(clone, '(.fromArray PersistentVector (.-arr args) false)')
    if name == 'some':
        before = '(when-let [s (seq coll)]\n    (or (pred (first s)) (recur pred (next s))))'
        after = '(let [some_seq_once__ (seq coll)]\n    (when some_seq_once__\n      (let [s some_seq_once__]\n        (or (pred (first s)) (recur pred (next s))))))'
        if body.count(before) != 1: raise ValueError('exact complete when-let site')
        body = body.replace(before, after)
    # to-array's result is an Object[], tagged as Clojure's is (#389).
    tag = '^objects ' if name == 'to-array' else ''
    return '(def ' + tag + name + '\n' + ('  ' + raw[nodes[2].start:nodes[2].end] + '\n' if doc else '') + '  (fn ' + body + '))'


def group_start(ids, recipe):
    starts = [i for i, entry in enumerate(recipe['forms']) if entry['id'] == ids[0]]
    if len(starts) != 1 or tuple(entry['id'] for entry in recipe['forms'][starts[0]:starts[0] + len(ids)]) != ids:
        raise ValueError('whole ordered runtime dependency group')
    return starts[0]


def verify_runtime(ids, recipe, patches=None):
    if recipe['upstream-commit'] != PIN:
        raise ValueError('wrong runtime pin')
    start = group_start(ids, recipe)
    originals = declarations(RUNTIME, 'runtime')
    transform = {PARAMETER_IDS: adapt_parameter, GRAPH_IDS: adapt_graph}[ids]
    for entry in recipe['forms'][start:start + len(ids)]:
        identity = entry['id']
        if sum(item['id'] == identity for item in recipe['forms']) != 1:
            raise ValueError('duplicate selection')
        form = originals[identity]
        patch = patches[identity] if patches is not None else read(entry['patch'])
        if (entry['source-sha256'] != digest(form['form'].encode())
                or patch['source-sha256'] != entry['source-sha256']
                or patch['replacement'] != transform(form['form'], form['name'])
                or len(Scanner(patch['replacement']).all()) != 1):
            raise ValueError(f'{identity}: whole source hash/body mismatch')
    return len(ids)


GUEST_SOURCES = {
    'upstream/core_macros': {'ASSERT': 'bootstrap/assert'},
    'upstream/defn': {'SOURCE': 'bootstrap/defn'},
    'upstream/when_let': {'SOURCE': 'when-let/adapted'},
    'record/public': {'SOURCE': 'record-macro-foundations/public',
                      'MACRO_SOURCE': 'record-macro-foundations/public-macro'},
    **{f'record/{name}': {'SOURCE': 'record-macro-foundations/' + name.replace('_', '-')}
       for name in ('label', 'emitter', 'factories', 'protocol_facts')},
}


def check_guest_source(module, rust):
    if ('Copyright (c) Rich Hickey. All rights reserved.' not in rust
            or 'SPDX-License-Identifier: EPL-1.0' not in rust):
        raise ValueError(f'{module}: missing copyright or license')
    includes = re.findall(
        r'(?m)^pub\(crate\)\s+const\s+(\w+):\s*&str\s*=\s*include_str!\(\s*"([^"]+)"\s*\);', rust)
    expected = GUEST_SOURCES[module]
    if sorted(name for name, _ in includes) != sorted(expected):
        raise ValueError(f'{module}: missing or duplicate guest source')
    for name, path in includes:
        target = repository_file(ROOT, f'docs/compatibility/{expected[name]}.sus')
        if (ROOT / 'crates/suss-compile/src/portable/macros' / Path(module).parent / path).resolve() != target.resolve():
            raise ValueError(f'{module}: wrong guest source for {name}')


BOOTSTRAP_FORMS = {
    'assert': ['*assert*'],
    'case-hash': ['case-string-hash-code', 'case-symbol-hash-code', 'case-hash-code'],
    'char': ['char'],
    'min-key': ['min-key'],
    'num': ['num'],
    'random': ['rand', 'rand-int'],
    'some-fn': ['some-fn'],
}


def bootstrap_hashes(text):
    selected = {name for names in BOOTSTRAP_FORMS.values() for name in names}
    hashes = {}
    for entry in extract_forms(text, 'runtime', 'exact-integers.sus').values():
        name = entry['name']
        if name in selected:
            if name in hashes:
                raise ValueError(f'duplicate bootstrap declaration {name}')
            hashes[name] = digest(entry['form'].encode())
    if selected != hashes.keys():
        raise ValueError(f'missing bootstrap declarations: {sorted(selected - hashes.keys())}')
    return hashes


# Required inputs are independent of the digest map. Dropping an entry
# from that map must fail in the same way as removing its file.
_CORE_CONTROLS = 'NOTICE cases.json probe-cases.json probe-equivalence-command.json'
BOOTSTRAP_EVIDENCE = {
    'assert': {
        'docs/compatibility/bootstrap/assert.sus',
        *(f'results/m12-assert/{name}' for name in
          'upstream-assert.clj assert-adapted.sus assert.patch cases.json command.json oracle.clj'.split()),
    },
    'case-hash': {f'results/m12-case-dispatch/{name}' for name in
                  ('clojure-case-primary-source.json', 'numeric-hash-cases.json', 'composite-hash-cases.json')},
    'char': {
        'docs/compatibility/character/NOTICE',
        'results/m12-character-coercion/upstream-char.clj',
        *(f'results/m12-character-coercion/{probe}/cases.json' for probe in
          'primary float-primary object-float-probe exact-number-primary effects'.split()),
    },
    'num': {f'docs/compatibility/num/{name}' for name in ('upstream-num.clj', 'num.patch', 'NOTICE')},
    'random': {f'results/m12-random/{probe}/{name}'
               for probe in ('public-effects', 'object-transformations-boxed')
               for name in ('cases.json', 'command.json', 'oracle.clj')},
    **{group: {f'results/m12-core-dependencies/{name}' for name in (files + _CORE_CONTROLS).split()}
       for group, files in {
           'min-key': 'upstream-min-key.clj min-key-shipped.sus min-key-shipped.patch min-key-shipped-adaptation.json ',
           'some-fn': 'upstream-some-fn.clj some-fn-adapted.sus some-fn.patch adaptation.json ',
       }.items()},
}


def verify_bootstrap_ledger(group, ledger, hashes):
    expected = {name: hashes[name] for name in BOOTSTRAP_FORMS[group]}
    if ledger['bootstrap_forms'] != expected:
        raise ValueError(f'{group}: changed bootstrap form')
    if re.search(r'"(?:crates|scripts)/', json.dumps(ledger)):
        raise ValueError(f'{group}: unexpected development file')
    if ledger['files'].keys() != BOOTSTRAP_EVIDENCE[group]:
        raise ValueError(f'{group}: unexpected evidence paths')
    for path, checksum in ledger['files'].items():
        if digest(repository_file(ROOT, path).read_bytes()) != checksum:
            raise ValueError(f'{group}: changed evidence {path}')


def verify_bootstrap():
    directory = 'docs/compatibility/bootstrap'
    hashes = bootstrap_hashes(repository_file(ROOT, f'{directory}/exact-integers.sus').read_text())
    for group in BOOTSTRAP_FORMS:
        verify_bootstrap_ledger(group, read(f'{directory}/clojure-{group}.json'), hashes)


def verify():
    verify_bootstrap()
    for module in GUEST_SOURCES:
        check_guest_source(module, repository_file(ROOT, f'crates/suss-compile/src/portable/macros/{module}.rs').read_text())
    verify_sequence()
    check_bitwise()
    verify_transducers()
    verify_dependencies(PARAMETERS)
    verify_dependencies(ANALYZER)
    verify_defn()
    verify_when_let()
    verify_factory_adaptations()
    verify_label_adaptations()
    verify_public_adaptations()
    verify_named_property_abi_adaptation()
    license_bytes = source('epl-v10.html')
    for folder in ('runtime/core-import', 'docs/compatibility/error-constructors'):
        if repository_file(ROOT, f'{folder}/epl-v10.html').read_bytes() != license_bytes:
            raise ValueError(f'{folder}: wrong EPL license')
    selection = read_recipe(ROOT)
    verify_runtime(PARAMETER_IDS, selection)
    verify_runtime(GRAPH_IDS, selection)
    recipe = {entry['id']: entry for entry in selection['forms']}
    if selection['upstream-commit'] != PIN or len(recipe) != len(selection['forms']):
        raise ValueError('wrong pin or duplicate core import')
    group_start(tuple(IDENTITIES), selection)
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
    print('Verified upstream forms, licenses, retained sources and compiled adaptations')
