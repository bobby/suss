#!/usr/bin/env python3
"""Record Suss's expected values from JVM Clojure, the oracle (#597).

tests/oracle/manifest.json lists each corpus: a JSON file of cases, each
{id, source, expected}, that a Rust test checks Suss against. `source` is
Suss source; `expected` is how JVM Clojure prints its value with pr-str,
or [:threw "Class: message"] when JVM Clojure throws. A case may hold
several forms and evaluates in `user`, after the corpus's prelude, if it
names one. tests/oracle/harness.clj runs the cases; it reads
(catch :default e ...) as (catch Throwable e ...).

To add a case, add {id, source} to the corpus and record it:

    python3 scripts/oracle.py record [name ...]   # needs `clojure` on the path
    python3 scripts/oracle.py --check             # no JVM; CI runs this

Recording stores a digest of the Clojure version, the harness, the prelude
and every case's id, source and expected value, so --check fails when any
of them changes without recording again.
"""
import hashlib
import json
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / 'tests/oracle/manifest.json'
HARNESS = 'tests/oracle/harness.clj'
TIMEOUT = 1800


def load_manifest(path=MANIFEST):
    return json.loads(path.read_text())


def digest(root, clojure, entry, cases):
    prelude = entry.get('prelude')
    data = {'clojure': clojure,
            'harness': (root / HARNESS).read_text(),
            'prelude': (root / prelude).read_text() if prelude else None,
            'cases': [[case['id'], case['source'], case.get('expected')] for case in cases]}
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
        command = ['clojure', '-Sdeps', '{:deps {org.clojure/clojure {:mvn/version "%s"}}}' % clojure,
                   '-M', str(root / HARNESS), str(root / prelude) if prelude else '', str(cases_path), str(out_path)]
        try:
            result = subprocess.run(command, capture_output=True, text=True, timeout=TIMEOUT)
        except FileNotFoundError:
            raise SystemExit('recording needs `clojure` on the path')
        if result.returncode:
            raise SystemExit(result.stderr + result.stdout)
        return out_path.read_text()


def expected_value(kind, text):
    return text if kind == 'V' else '[:threw %s]' % json.dumps(text)


def record(entry, clojure, root=ROOT, run=run_clojure):
    path = root / entry['corpus']
    corpus = json.loads(path.read_text())
    cases = corpus['cases']
    problems = validate_cases(cases)
    if problems:
        raise SystemExit(f'{entry["name"]}: ' + '; '.join(problems))
    observed = parse_output(run(root, clojure, entry.get('prelude'), [(c['id'], c['source']) for c in cases]))
    problems = [f'{c["id"]}: not evaluated' for c in cases if c['id'] not in observed]
    problems += [f'{i}: prints a lone surrogate, which a JSON corpus cannot hold'
                 for i, (kind, text) in observed.items() if any(0xD800 <= ord(ch) <= 0xDFFF for ch in text)]
    if problems:
        raise SystemExit(f'{entry["name"]}: ' + '; '.join(problems))
    recorded = [{'id': c['id'], 'source': c['source'], 'expected': expected_value(*observed[c['id']])}
                for c in cases]
    corpus = {'schema': 1, 'clojure': clojure, 'cases-sha256': digest(root, clojure, entry, recorded),
              'cases': recorded}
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
    return problems


def check_entry(entry, clojure, root=ROOT):
    """Problems that make a corpus stale or unreadable; empty when current."""
    path = root / entry['corpus']
    if not path.exists():
        return [f'missing corpus {entry["corpus"]}']
    corpus = json.loads(path.read_text())
    cases = corpus.get('cases', [])
    problems = validate_cases(cases)
    problems += [f'{case.get("id")}: not recorded' for case in cases if not isinstance(case.get('expected'), str)]
    if corpus.get('clojure') != clojure:
        problems.append(f'recorded on Clojure {corpus.get("clojure")}, manifest says {clojure}')
    if corpus.get('cases-sha256') != digest(root, clojure, entry, cases):
        problems.append('cases, expected values, prelude or harness changed since recording')
    for reader in entry.get('readers', []):
        reader_path = root / reader
        if not reader_path.exists() or entry['corpus'] not in reader_path.read_text():
            problems.append(f'{reader} does not read {entry["corpus"]}')
    return problems


def main(argv):
    manifest = load_manifest()
    clojure = manifest['clojure']
    entries = {entry['name']: entry for entry in manifest['corpora']}
    if argv == ['--check']:
        failed = False
        total = 0
        for entry in manifest['corpora']:
            problems = check_entry(entry, clojure)
            if problems:
                failed = True
                print(f'{entry["name"]}: ' + '; '.join(problems) + '; run python3 scripts/oracle.py record ' + entry['name'])
            else:
                total += len(json.loads((ROOT / entry['corpus']).read_text())['cases'])
        if failed:
            return 1
        print(f'{len(entries)} corpora, {total} JVM Clojure {clojure} cases current')
        return 0
    if argv[:1] == ['record']:
        names = argv[1:] or list(entries)
        unknown = [name for name in names if name not in entries]
        if unknown:
            raise SystemExit('unknown corpus: ' + ', '.join(unknown))
        for name in names:
            print(f'{name}: {record(entries[name], clojure)} cases recorded on JVM Clojure {clojure}')
        return 0
    raise SystemExit('usage: oracle.py --check | record [name ...]')


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
