#!/usr/bin/env python3
"""Record Suss's expected values from JVM Clojure, the oracle (#597).

tests/oracle/manifest.json lists each corpus: a JSON file of cases, each
{id, source, expected}, that a Rust test checks Suss against. `source` is
Suss source; `expected` is how JVM Clojure prints the value with pr-str.
A corpus may name a prelude, a Clojure file evaluated before its cases.
Cases write (catch :default e ...), which the JVM reads as
(catch Exception e ...).

To add a case, add {id, source} to the corpus and record it:

    python3 scripts/oracle.py record [name ...]   # needs `clojure` on the path
    python3 scripts/oracle.py --check             # no JVM; CI runs this

Recording stores a digest of the Clojure version, the prelude and every
case's id and source, so --check fails when a case changes without being
recorded again.
"""
import hashlib
import json
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / 'tests/oracle/manifest.json'
HARNESS = '''
(doseq [[id form] %s]
  (println (str id "\\t" (pr-str (try (eval form)
                                     (catch Throwable t [:oracle-error (str (class t)) (ex-message t)]))))))
'''


def load_manifest(path=MANIFEST):
    return json.loads(path.read_text())


def prelude_text(root, entry):
    prelude = entry.get('prelude')
    return (root / prelude).read_text() if prelude else '(ns oracle.%s)\n' % entry['name']


def digest(clojure, prelude, cases):
    data = {'clojure': clojure, 'prelude': prelude,
            'cases': [[case['id'], case['source']] for case in cases]}
    return hashlib.sha256(json.dumps(data, sort_keys=True, separators=(',', ':')).encode()).hexdigest()


def jvm_source(source):
    """A case's source as JVM Clojure reads it."""
    return source.replace('(catch :default e ', '(catch Exception e ')


def program(prelude, cases):
    pairs = ' '.join(f'[{json.dumps(case["id"])} (quote {jvm_source(case["source"])})]' for case in cases)
    return prelude + HARNESS % f'[{pairs}]'


def parse_output(output):
    observed = {}
    for line in output.splitlines():
        identifier, printed = line.split('\t', 1)
        observed[identifier] = printed
    return observed


def run_clojure(clojure, text):
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / 'oracle.clj'
        path.write_text(text)
        result = subprocess.run(
            ['clojure', '-Sdeps', '{:deps {org.clojure/clojure {:mvn/version "%s"}}}' % clojure,
             '-M', str(path)],
            capture_output=True, text=True)
    if result.returncode:
        raise SystemExit(result.stderr + result.stdout)
    return result.stdout


def record(entry, clojure, root=ROOT, run=run_clojure):
    path = root / entry['corpus']
    corpus = json.loads(path.read_text())
    cases = corpus['cases']
    problems = validate_ids(cases)
    if problems:
        raise SystemExit(f'{entry["name"]}: ' + '; '.join(problems))
    prelude = prelude_text(root, entry)
    observed = parse_output(run(clojure, program(prelude, cases)))
    missing = [case['id'] for case in cases if case['id'] not in observed]
    errors = [f'{i} {printed}' for i, printed in observed.items() if printed.startswith('[:oracle-error')]
    if missing or errors:
        raise SystemExit(f'{entry["name"]}: JVM Clojure cannot evaluate: ' + ', '.join(missing + errors))
    corpus = {'schema': 1, 'clojure': clojure, 'cases-sha256': digest(clojure, prelude, cases),
              'cases': [{'id': case['id'], 'source': case['source'], 'expected': observed[case['id']]}
                        for case in cases]}
    path.write_text(json.dumps(corpus, indent=2, ensure_ascii=False) + '\n')
    return len(cases)


def validate_ids(cases):
    problems = []
    seen = set()
    for case in cases:
        identifier = case.get('id')
        if not isinstance(identifier, str) or not identifier or '\t' in identifier or '\n' in identifier:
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
    problems = validate_ids(cases)
    problems += [f'{case.get("id")}: not recorded' for case in cases if not isinstance(case.get('expected'), str)]
    if corpus.get('clojure') != clojure:
        problems.append(f'recorded on Clojure {corpus.get("clojure")}, manifest says {clojure}')
    if corpus.get('cases-sha256') != digest(clojure, prelude_text(root, entry), cases):
        problems.append('cases changed since recording')
    name = Path(entry['corpus']).name
    for reader in entry.get('readers', []):
        reader_path = root / reader
        if not reader_path.exists() or name not in reader_path.read_text():
            problems.append(f'{reader} does not read {name}')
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
