#!/usr/bin/env python3
"""Record Suss's expected values from JVM Clojure, the oracle (#597).

tests/oracle/manifest.json lists each corpus: a JSON file of cases, each
{id, source, expected}, that a Rust test checks Suss against. `source` is
Suss source; `expected` is how JVM Clojure prints its value with pr-str,
or, when JVM Clojure throws, `threw` holds "Class: message" instead and
Suss must throw too. A printed value
with a lone UTF-16 surrogate is kept as `expected-utf16`, its code units.
A corpus's `known-failures` maps case ids to issues and survives
recording. A case may hold several forms and evaluates in `user`, after
the corpus's prelude, if it names one. tests/oracle/harness.clj runs the
cases; it reads (catch :default e ...) as (catch Throwable e ...).
A prelude may require a namespace from tests/oracle/preludes, which is on
the JVM's classpath; the entry lists such files under `sources`.

A case JVM Clojure can't compile or link (an unresolved symbol,
namespace or class, a missing field or method, or js/ interop) is refused: recording it as a throw would let any Suss failure
pass. A case for a Suss platform choice that Clojure leaves to the host,
such as one-unit-string characters, or for a Suss internal, is marked
"oracle": "suss" with a "why"; its expected value is Suss's own, kept as
written, and the JVM doesn't run it. One that constructs core types
directly is also "privileged": Suss evaluates it as core.

To add a case, add {id, source} to the corpus and record it:

    python3 scripts/oracle.py record [name ...]   # needs `clojure` on the path
    python3 scripts/oracle.py --check             # no JVM; CI runs this

Recording stores a digest of the Clojure version, the harness, the prelude
and its sources, and every case's id, source and expected value, so --check
fails when any of them changes without recording again.
"""
import hashlib
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / 'tests/oracle/manifest.json'
HARNESS = 'tests/oracle/harness.clj'
PRELUDES = 'tests/oracle/preludes'
TIMEOUT = 1800


def read_json(path):
    def unique(pairs):
        result = dict(pairs)
        if len(result) != len(pairs):
            raise ValueError(f'{path}: duplicate JSON key')
        return result

    return json.loads(path.read_text(), object_pairs_hook=unique)


def load_manifest(path=MANIFEST):
    return read_json(path)


def digest(root, clojure, entry, cases):
    prelude = entry.get('prelude')
    data = {'clojure': clojure,
            'harness': (root / HARNESS).read_text(),
            'prelude': (root / prelude).read_text() if prelude else None,
            'cases': [[case['id'], case['source'], case.get('expected'), case.get('expected-utf16'), case.get('threw'),
                       case.get('oracle'), case.get('why'), case.get('privileged')] for case in cases]}
    pins = [[case['id'], case['clojure']] for case in cases if 'clojure' in case]
    if pins:
        data['case-versions'] = pins
    if entry.get('sources'):
        data['sources'] = [[path, (root / path).read_text()] for path in entry['sources']]
    return hashlib.sha256(json.dumps(data, sort_keys=True, separators=(',', ':')).encode()).hexdigest()


def parse_output(output):
    """{id: (kind, text)} from the harness's lines."""
    observed = {}
    for line in output.split('\n'):
        if line:
            identifier, kind, text = line.split('\t', 2)
            observed[identifier] = (kind, json.loads('"' + text + '"'))
    return observed


def run_clojure(root, clojure, prelude, cases):
    """The harness's output for cases, a list of [id source] pairs."""
    with tempfile.TemporaryDirectory() as directory:
        cases_path = Path(directory) / 'cases.edn'
        out_path = Path(directory) / 'out.tsv'
        cases_path.write_text('[' + '\n'.join(f'[{json.dumps(i)} {json.dumps(s)}]' for i, s in cases) + ']')
        deps = '{:paths [%s] :deps {org.clojure/clojure {:mvn/version "%s"}}}' % (json.dumps(str(root / PRELUDES)), clojure)
        command = ['clojure', '-Sdeps', deps,
                   '-M', str(root / HARNESS), str(root / prelude) if prelude else '', str(cases_path), str(out_path)]
        try:
            result = subprocess.run(command, capture_output=True, text=True, timeout=TIMEOUT)
        except FileNotFoundError:
            raise SystemExit('recording needs `clojure` on the path')
        if result.returncode:
            raise SystemExit(result.stderr + result.stdout)
        return out_path.read_text()


def expected_fields(kind, text):
    """A case's recorded expectation. JSON strings can't hold a lone UTF-16
    surrogate, so a value that prints one is kept as its UTF-16 code units."""
    if kind != 'V':
        return {'threw': text}
    if any(0xD800 <= ord(ch) <= 0xDFFF for ch in text):
        units = text.encode('utf-16-le', 'surrogatepass')
        return {'expected-utf16': [int.from_bytes(units[i:i + 2], 'little') for i in range(0, len(units), 2)]}
    return {'expected': text}


UNRUNNABLE = re.compile(
    r'(java\.lang\.RuntimeException: (Unable to resolve symbol|No such namespace|Unable to resolve var|No such var)'
    r'|java\.lang\.ClassNotFoundException'
    r'|java\.lang\.IllegalArgumentException: (Unable to resolve classname|No matching (field|method|ctor)))')
# Host interop the JVM would quietly reinterpret: js/Error is java.lang.Error.
HOST = re.compile(r'\bjs/')


IDENTITY = re.compile(r'(?<!")(#object\[|#error \{)')


def suss_only(case):
    return case.get('oracle') == 'suss'


def record(entry, clojure, root=ROOT, run=run_clojure, allow_unrunnable=False):
    path = root / entry['corpus']
    corpus = read_json(path)
    cases = corpus['cases']
    problems = validate_cases(cases)
    if problems:
        raise SystemExit(f'{entry["name"]}: ' + '; '.join(problems))
    jvm = [c for c in cases if not suss_only(c)]
    # A case opting into a newer language feature runs in its own JVM
    # cohort. A version change must not silently re-record older expectations.
    groups = {}
    for case in jvm:
        groups.setdefault(case.get('clojure', clojure), []).append((case['id'], case['source']))
    observed = {}
    for version, inputs in groups.items():
        observed.update(parse_output(run(root, version, entry.get('prelude'), inputs)))
    problems = [f'{c["id"]}: not evaluated' for c in jvm if c['id'] not in observed]
    if not allow_unrunnable:
        problems += [f'{i}: JVM Clojure cannot compile it: {text}' for i, (kind, text) in observed.items()
                     if kind == 'E' and UNRUNNABLE.match(text)]
    problems += [f'{c["id"]}: uses js/ interop; make it Suss-only or rewrite it' for c in jvm if HOST.search(c['source'])]
    problems += [f'{i}: prints a JVM object or stack trace, which differs run to run; observe ex-message or data instead'
                 for i, (kind, text) in observed.items() if kind == 'V' and IDENTITY.search(text)]
    if problems:
        raise SystemExit(f'{entry["name"]}: ' + '; '.join(problems))
    recorded = [dict(c) if suss_only(c) else {**{k: c[k] for k in ('id', 'source', 'clojure') if k in c}, **expected_fields(*observed[c['id']])}
                for c in cases]
    known = corpus.get('known-failures')
    corpus = {'schema': 1, 'clojure': clojure, 'cases-sha256': digest(root, clojure, entry, recorded)}
    if known:
        corpus['known-failures'] = known
    corpus['cases'] = recorded
    path.write_text(json.dumps(corpus, indent=2) + '\n')
    return len(cases)


def validate_cases(cases):
    problems = []
    seen = set()
    for case in cases:
        identifier = case.get('id')
        if not isinstance(identifier, str) or not identifier or any(ch in identifier for ch in '\t\n\r'):
            problems.append(f'bad id {identifier!r}')
        elif identifier in seen:
            problems.append(f'duplicate id {identifier}')
        seen.add(identifier)
        if not isinstance(case.get('source'), str):
            problems.append(f'{identifier}: source is not a string')
        if 'clojure' in case and (suss_only(case) or case['clojure'] != '1.13.0-alpha12'):
            problems.append(f'{identifier}: invalid case-specific Clojure pin')
        recorded = isinstance(case.get('expected'), str) or isinstance(case.get('expected-utf16'), list)
        if suss_only(case) and not (isinstance(case.get('why'), str) and case['why'] and recorded):
            problems.append(f'{identifier}: a Suss-only case needs a why and an expected value')
    return problems


def required_sources(root, entry):
    """The namespace files in tests/oracle/preludes that the entry's prelude names."""
    prelude = entry.get('prelude')
    if not prelude or not (root / PRELUDES).is_dir():
        return []
    text = (root / prelude).read_text()
    found = []
    for path in sorted((root / PRELUDES).iterdir()):
        declared = re.match(r'(?:\s|;[^\n]*\n)*\(ns\s+([^\s()]+)', path.read_text())
        # A prelude may itself switch to user; only other namespaces are sources.
        if declared and declared.group(1) != 'user' and path != root / prelude and re.search(r'(?<![\w.*+!?/-])' + re.escape(declared.group(1)) + r'(?![\w.*+!?/-])', text):
            found.append(path.relative_to(root).as_posix())
    return found


def check_entry(entry, clojure, root=ROOT):
    """Problems that make a corpus stale or unreadable; empty when current."""
    path = root / entry['corpus']
    if not path.exists():
        return [f'missing corpus {entry["corpus"]}']
    corpus = read_json(path)
    cases = corpus.get('cases', [])
    problems = validate_cases(cases)
    if type(corpus.get('schema')) is not int or corpus['schema'] != 1:
        problems.append('expected corpus schema 1')
    results = {'expected', 'expected-utf16', 'threw'}
    allowed = results | {'id', 'source', 'oracle', 'why', 'privileged', 'clojure'}
    for case in cases:
        identifier = case.get('id')
        if case.keys() - allowed:
            problems.append(f'{identifier}: unknown case fields')
        if not results.intersection(case):
            problems.append(f'{identifier}: not recorded')
        elif len(results.intersection(case)) != 1:
            problems.append(f'{identifier}: multiple observations')
        elif 'expected-utf16' in case:
            units = case['expected-utf16']
            if not isinstance(units, list) or any(type(u) is not int or not 0 <= u <= 65535 for u in units):
                problems.append(f'{identifier}: invalid UTF-16 units')
        elif not isinstance(case.get('expected', case.get('threw')), str):
            problems.append(f'{identifier}: invalid observation')
    ids = {case.get('id') for case in cases}
    problems += [f'known failure {i} is not a case' for i in corpus.get('known-failures', {}) if i not in ids]
    if corpus.get('clojure') != clojure:
        problems.append(f'recorded on Clojure {corpus.get("clojure")}, manifest says {clojure}')
    if corpus.get('cases-sha256') != digest(root, clojure, entry, cases):
        problems.append('cases, expected values, prelude or harness changed since recording')
    problems += [f'prelude uses {path}; list it under sources' for path in required_sources(root, entry)
                 if path not in entry.get('sources', [])]
    for reader in entry.get('readers', []):
        reader_path = root / reader
        if not reader_path.exists() or entry['corpus'] not in reader_path.read_text():
            problems.append(f'{reader} does not read {entry["corpus"]}')
    return problems


def check_libraries(root, clojure, replay=False):
    """Verify immutable upstream projects separately from expression fixtures."""
    lock = read_json(root / 'tests/oracle/libraries.json')
    if lock['clojure'] != clojure:
        raise ValueError('library oracle version differs from the expression oracle')
    projects = root / 'vendor/portability'
    rows = lock['libraries']
    names = {row['repo'].split('/')[-1] for row in rows}
    if len(rows) < 3 or len(names) != len(rows) or names != {p.name for p in projects.iterdir()}:
        raise ValueError('missing, duplicate or unexpected portability library')
    for row in rows:
        repo = row['repo']
        if not (re.fullmatch(r'[\w.-]+/[\w.-]+', repo) and re.fullmatch(r'[0-9a-f]{40}', row['revision'])
                and row['license'] and row['source'] != row['tests']):
            raise ValueError(f'{repo}: incomplete provenance')
        base = projects / repo.split('/')[-1]
        files = {p.relative_to(base).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
                 for p in base.rglob('*') if p.is_file()}
        if files != row['sha256'] or not any(path.startswith('LICENSE') for path in files):
            raise ValueError(f'{repo}: pinned files differ')
        for path, key in zip(row['roots'], ['source', 'tests'], strict=True):
            filename = row[key].replace('.', '/').replace('-', '_') + '.cljc'
            if f'{path}/{filename}' not in files:
                raise ValueError(f'{repo}: missing {key} namespace')
        counts = row['jvm']
        if not counts or any(type(n) is not int or n <= 0 for n in counts.values()):
            raise ValueError(f'{repo}: expected named tests with assertions')
        result = row['suss']
        if 'tests-error' in result:
            if not result['tests-error'] or 'observations' in result:
                raise ValueError(f'{repo}: ambiguous blocked suite')
        else:
            observations = result['observations']
            if ('source-error' in result or observations.keys() != counts.keys()
                    or any(len(v) != 3 or any(type(n) is not int or n < 0 for n in v)
                           or sum(v) != counts[k] for k, v in observations.items())):
                raise ValueError(f'{repo}: test identities or assertion counts differ')
        if replay:
            replay_library(root, base, row, clojure)


def replay_library(root, base, row, clojure):
    ns = row['tests']
    paths = json.dumps([str(base / directory) for directory in row['roots']])
    deps = '{:paths %s :deps {org.clojure/clojure {:mvn/version "%s"}}}' % (paths, clojure)
    driver = (root / 'tests/oracle/fixtures/library-run.cljc').read_text()
    source = (f"(ns user (:require [clojure.test :as t] [{ns}]))\n"
              f"(println \"VERSION\" (clojure-version))\n{driver}\n(observe-library '{ns})")
    with tempfile.TemporaryDirectory() as directory:
        result = subprocess.run(['clojure', '-Srepro', '-Sdeps', deps, '-M', '-e', source],
                                cwd=directory, capture_output=True, text=True, timeout=TIMEOUT)
    counts = row['jvm']
    expected = [f'VAR {name} {n} 0 0' for name, n in counts.items()]
    total = f'TOTAL {ns} {len(counts)} {sum(counts.values())} 0 0'
    expected.extend([total, f'VERSION {clojure}'])
    actual = [line for line in result.stdout.splitlines() if line.startswith(('VAR ', 'TOTAL ', 'VERSION '))]
    if result.returncode or sorted(actual) != sorted(expected):
        raise ValueError(f'{ns}: JVM observations differ\n{result.stderr}\n{result.stdout}')
    print(total)


def main(argv):
    manifest = load_manifest()
    clojure = manifest['clojure']
    entries = {entry['name']: entry for entry in manifest['corpora']}
    if argv == ['--libraries']:
        check_libraries(ROOT, clojure, replay=True)
        return 0
    if argv == ['--check']:
        check_libraries(ROOT, clojure)
        failed = False
        if len(entries) != len(manifest['corpora']):
            raise ValueError('duplicate manifest name')
        jvm = probes = 0
        for entry in manifest['corpora']:
            problems = check_entry(entry, clojure)
            if problems:
                failed = True
                print(f'{entry["name"]}: ' + '; '.join(problems) + '; run python3 scripts/oracle.py record ' + entry['name'])
            else:
                cases = read_json(ROOT / entry['corpus'])['cases']
                local = sum(map(suss_only, cases))
                probes += local
                jvm += len(cases) - local
        if failed:
            return 1
        print(f'{len(entries)} corpora, {jvm} JVM Clojure cases and {probes} Suss probes current')
        return 0
    if argv[:1] == ['record']:
        names = argv[1:] or list(entries)
        unknown = [name for name in names if name not in entries]
        if unknown:
            raise SystemExit('unknown corpus: ' + ', '.join(unknown))
        for name in names:
            print(f'{name}: {record(entries[name], clojure)} cases recorded with pinned oracle versions')
        return 0
    raise SystemExit('usage: oracle.py --check | --libraries | record [name ...]')


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
