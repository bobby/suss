import json
import shutil
import tempfile
import unittest
from pathlib import Path

import oracle


class OracleTest(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.root = Path(self.directory.name)
        (self.root / 'tests/oracle').mkdir(parents=True)
        shutil.copy(oracle.ROOT / oracle.HARNESS, self.root / oracle.HARNESS)
        (self.root / 'reader.rs').write_text('include_str!("../tests/oracle/x-cases.json")')
        self.entry = {'name': 'x', 'corpus': 'tests/oracle/x-cases.json', 'readers': ['reader.rs']}
        self.write([{'id': 'one', 'source': '(+ 1 2)'}, {'id': 'two', 'source': '(/ 1 0)'}])

    def tearDown(self):
        self.directory.cleanup()

    def write(self, cases):
        (self.root / self.entry['corpus']).write_text(json.dumps({'cases': cases}))

    def corpus(self):
        return json.loads((self.root / self.entry['corpus']).read_text())

    def fake_run(self, root, clojure, prelude, cases):
        return 'one\tV\t3\ntwo\tE\tjava.lang.ArithmeticException: Divide by zero\n'

    def test_rejects_ambiguous_or_malformed_observations(self):
        oracle.record(self.entry, '1.12.6', self.root, self.fake_run)
        path = self.root / self.entry['corpus']
        original = path.read_text()
        for extra in [{'threw': 'also throws'}, {'extra': 1}, {'expected': True},
                      {'expected-utf16': [False]}, {'expected-utf16': [65536]}]:
            corpus = json.loads(original)
            case = corpus['cases'][0]
            if 'expected-utf16' in extra:
                del case['expected']
            case.update(extra)
            corpus['cases-sha256'] = oracle.digest(self.root, '1.12.6', self.entry, corpus['cases'])
            path.write_text(json.dumps(corpus))
            self.assertTrue(oracle.check_entry(self.entry, '1.12.6', self.root), extra)
        path.write_text(original.replace('"schema": 1', '"schema": true'))
        self.assertTrue(oracle.check_entry(self.entry, '1.12.6', self.root))
        path.write_text(original.replace('"schema": 1', '"schema": 1, "schema": 1'))
        with self.assertRaisesRegex(ValueError, 'duplicate JSON key'):
            oracle.check_entry(self.entry, '1.12.6', self.root)

    def test_record_fills_expected_and_check_accepts_it(self):
        self.assertEqual(oracle.record(self.entry, '1.12.6', self.root, self.fake_run), 2)
        cases = self.corpus()['cases']
        self.assertEqual(cases[0]['expected'], '3')
        self.assertEqual(cases[1]['threw'], 'java.lang.ArithmeticException: Divide by zero')
        self.assertEqual(oracle.check_entry(self.entry, '1.12.6', self.root), [])

    def test_check_rejects_edits_after_recording(self):
        stale = 'cases, expected values, prelude or harness changed since recording'
        for edit in (lambda c: c['cases'][0].update(source='(+ 1 4)'),
                     lambda c: c['cases'][0].update(expected='4'),
                     lambda c: c['cases'].reverse()):
            oracle.record(self.entry, '1.12.6', self.root, self.fake_run)
            corpus = self.corpus()
            edit(corpus)
            (self.root / self.entry['corpus']).write_text(json.dumps(corpus))
            self.assertIn(stale, oracle.check_entry(self.entry, '1.12.6', self.root))
        oracle.record(self.entry, '1.12.6', self.root, self.fake_run)
        (self.root / oracle.HARNESS).write_text(';; changed')
        self.assertIn(stale, oracle.check_entry(self.entry, '1.12.6', self.root))
        # A namespace the prelude requires is part of the recording too.
        (self.root / 'provider.cljc').write_text('(ns provider)')
        self.entry['sources'] = ['provider.cljc']
        oracle.record(self.entry, '1.12.6', self.root, self.fake_run)
        self.assertEqual(oracle.check_entry(self.entry, '1.12.6', self.root), [])
        (self.root / 'provider.cljc').write_text('(ns provider) (def f 1)')
        self.assertIn(stale, oracle.check_entry(self.entry, '1.12.6', self.root))

    def test_check_requires_prelude_namespaces_listed_as_sources(self):
        (self.root / oracle.PRELUDES).mkdir(parents=True)
        (self.root / oracle.PRELUDES / 'my_provider.cljc').write_text(';; provider\n(ns my-provider)\n')
        (self.root / oracle.PRELUDES / 'other.cljc').write_text('(def other 1)\n')
        (self.root / 'prelude.cljc').write_text('(ns user (:require [my-provider :as p]))\n')
        self.entry['prelude'] = 'prelude.cljc'
        oracle.record(self.entry, '1.12.6', self.root, self.fake_run)
        missing = 'prelude uses tests/oracle/preludes/my_provider.cljc; list it under sources'
        self.assertIn(missing, oracle.check_entry(self.entry, '1.12.6', self.root))
        self.entry['sources'] = ['tests/oracle/preludes/my_provider.cljc']
        oracle.record(self.entry, '1.12.6', self.root, self.fake_run)
        self.assertEqual(oracle.check_entry(self.entry, '1.12.6', self.root), [])
        # Only a whole namespace name counts.
        (self.root / 'prelude.cljc').write_text('(def my-provider-x 1)\n')
        self.entry.pop('sources')
        oracle.record(self.entry, '1.12.6', self.root, self.fake_run)
        self.assertEqual(oracle.check_entry(self.entry, '1.12.6', self.root), [])

    def test_check_rejects_unrecorded_case_other_clojure_and_missing_reader(self):
        oracle.record(self.entry, '1.12.6', self.root, self.fake_run)
        corpus = self.corpus()
        corpus['cases'].append({'id': 'new', 'source': '(inc 1)'})
        (self.root / self.entry['corpus']).write_text(json.dumps(corpus))
        (self.root / 'reader.rs').write_text('include_str!("old-x-cases.json")')
        problems = oracle.check_entry(self.entry, '1.12.7', self.root)
        self.assertIn('new: not recorded', problems)
        self.assertTrue(any('manifest says 1.12.7' in problem for problem in problems))
        self.assertIn('reader.rs does not read tests/oracle/x-cases.json', problems)

    def test_lone_surrogates_record_as_utf16_and_known_failures_survive(self):
        corpus = {'known-failures': {'one': '#1'}, 'cases': [{'id': 'one', 'source': '1'}, {'id': 'two', 'source': '2'}]}
        (self.root / self.entry['corpus']).write_text(json.dumps(corpus))
        oracle.record(self.entry, '1.12.6', self.root,
                      lambda *_: 'one\tV\t\\u0022\\ud800\\u0022\ntwo\tV\t\\u0022\\ud83d\\ude00\\u0022\n')
        corpus = self.corpus()
        self.assertEqual(corpus['known-failures'], {'one': '#1'})
        self.assertEqual(corpus['cases'][0]['expected-utf16'], [0x22, 0xD800, 0x22])
        self.assertEqual(corpus['cases'][1]['expected'], '"\U0001F600"')
        self.assertEqual(oracle.check_entry(self.entry, '1.12.6', self.root), [])

    def test_suss_only_cases_keep_their_value_and_skip_the_jvm(self):
        pinned = {'id': 'chars', 'source': '(seq "ab")', 'oracle': 'suss',
                  'why': 'characters are one-unit strings', 'expected': '("a" "b")'}
        self.write([{'id': 'one', 'source': '(+ 1 2)'}, pinned])
        seen = []
        oracle.record(self.entry, '1.12.6', self.root,
                      lambda root, clojure, prelude, cases: seen.extend(cases) or 'one\tV\t3\n')
        self.assertEqual(seen, [('one', '(+ 1 2)')])
        self.assertEqual(self.corpus()['cases'][1], pinned)
        self.assertEqual(oracle.check_entry(self.entry, '1.12.6', self.root), [])
        self.write([{'id': 'chars', 'source': '(seq "ab")', 'oracle': 'suss', 'expected': '("a" "b")'}])
        with self.assertRaises(SystemExit):
            oracle.record(self.entry, '1.12.6', self.root, self.fake_run)

    def test_check_rejects_unknown_known_failures(self):
        oracle.record(self.entry, '1.12.6', self.root, self.fake_run)
        corpus = self.corpus()
        corpus['known-failures'] = {'gone': '#1'}
        (self.root / self.entry['corpus']).write_text(json.dumps(corpus))
        self.assertIn('known failure gone is not a case', oracle.check_entry(self.entry, '1.12.6', self.root))

    def test_record_refuses_js_interop(self):
        self.write([{'id': 'one', 'source': '(js/Error. "x")'}, {'id': 'two', 'source': '1'}])
        with self.assertRaises(SystemExit):
            oracle.record(self.entry, '1.12.6', self.root, lambda *_: 'one\tV\t1\ntwo\tV\t1\n')

    def test_record_refuses_cases_the_jvm_cannot_compile(self):
        unresolved = 'one\tE\tjava.lang.RuntimeException: Unable to resolve symbol: probe in this context\ntwo\tV\t1\n'
        with self.assertRaises(SystemExit):
            oracle.record(self.entry, '1.12.6', self.root, lambda *_: unresolved)
        oracle.record(self.entry, '1.12.6', self.root, lambda *_: unresolved, allow_unrunnable=True)
        with self.assertRaises(SystemExit):
            oracle.record(self.entry, '1.12.6', self.root,
                          lambda *_: 'one\tV\t#object[user$eval1$fn__2 0x1f]\ntwo\tV\t1\n')

    def test_record_rejects_missing_cases_and_duplicate_ids(self):
        with self.assertRaises(SystemExit):
            oracle.record(self.entry, '1.12.6', self.root, lambda *_: 'one\tV\t3\n')
        self.write([{'id': 'one', 'source': '1'}, {'id': 'one', 'source': '2'}])
        with self.assertRaises(SystemExit):
            oracle.record(self.entry, '1.12.6', self.root, self.fake_run)

    def test_parse_output_splits_only_on_newline(self):
        self.assertEqual(oracle.parse_output('a\tV\t\\u0022x\\u2028y\\u000a\\u0022\n'), {'a': ('V', '"x\u2028y\n"')})

    @unittest.skipUnless(shutil.which('clojure'), 'needs JVM Clojure')
    def test_harness_on_jvm_clojure(self):
        cases = {
            'namespaced-map': ('{:a/x 1 :a/y 2}', '{:a/x 1, :a/y 2}'),
            'user-ns': ('(def leak 5)', "#'user/leak"),
            'auto-keyword': ('::k', ':user/k'),
            'separator': ('(str "a\\u2028b")', '"a\u2028b"'),
            'regex-newline': ('(re-pattern "x\\n")', '#"x\n"'),
            'prints': ('(println "noise") 1', '1'),
            'catch-in-string': ('(str "(catch :default e " 1)', '"(catch :default e 1"'),
            'catch-default': ('(try (assert false)\n (catch :default\n  ex :threw))', ':threw'),
            'reader-conditional': ('#?(:clj 1 :cljs 2)', '1'),
            'throws': ('(/ 1 0)', None),
            'caught-vector': ('(try (/ 1 0) (catch :default e [:threw (ex-message e)]))', '[:threw "Divide by zero"]'),
            'object-in-string': ('(pr-str "#object[")', '"\\"#object[\\""'),
            'wrapped-cause': ('(throw (ex-info "outer" {} (ex-info "inner" {})))', None),
            'prelude': ('(twice 4)', '8'),
            'prelude-conditional': ('side', ':clj'),
            'prelude-catch': ('(guarded)', ':caught'),
            'prelude-requires': ('(p/f)', ':provided'),
        }
        # A .cljc prelude takes the :clj branch and may use (catch :default ...).
        (self.root / 'prelude.cljc').write_text(
            '(defn twice [x] (* 2 x))\n(def side #?(:clj :clj :default :suss))\n'
            '(defn guarded [] (try (/ 1 0) (catch :default e :caught)))\n'
            '(require \'[harness-provider :as p])\n')
        # A prelude can require a namespace from tests/oracle/preludes.
        (self.root / oracle.PRELUDES).mkdir(parents=True)
        (self.root / oracle.PRELUDES / 'harness_provider.cljc').write_text('(ns harness-provider)\n(defn f [] :provided)\n')
        self.entry['prelude'] = 'prelude.cljc'
        self.write([{'id': i, 'source': s} for i, (s, _) in cases.items()])
        oracle.record(self.entry, '1.12.6', self.root)
        recorded = {case['id']: case for case in self.corpus()['cases']}
        self.assertEqual({i: c.get('expected') for i, c in recorded.items()}, {i: e for i, (_, e) in cases.items()})
        self.assertEqual(recorded['throws']['threw'], 'java.lang.ArithmeticException: Divide by zero')
        self.assertEqual(recorded['wrapped-cause']['threw'], 'clojure.lang.ExceptionInfo: outer')

    def test_manifest_corpora_are_current(self):
        manifest = oracle.load_manifest()
        for entry in manifest['corpora']:
            self.assertEqual(oracle.check_entry(entry, manifest['clojure']), [], entry['name'])


class LibraryLock(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.lock = self.root / 'tests/oracle/libraries.json'
        self.lock.parent.mkdir(parents=True)
        shutil.copy(oracle.ROOT / 'tests/oracle/libraries.json', self.lock)
        shutil.copytree(oracle.ROOT / 'vendor/portability', self.root / 'vendor/portability')
        self.clojure = oracle.load_manifest()['clojure']

    def test_missing_or_substituted_test_cannot_hide_behind_equal_counts(self):
        for replace in [True, False]:
            lock = oracle.read_json(oracle.ROOT / 'tests/oracle/libraries.json')
            actual = lock['libraries'][0]['suss']['observations']
            name = next(iter(actual))
            counts = actual.pop(name)
            if replace:
                actual[name + '-substitute'] = counts
            self.lock.write_text(json.dumps(lock))
            with self.assertRaisesRegex(ValueError, 'test identities'):
                oracle.check_libraries(self.root, self.clojure)

    def test_changed_source_fails_even_when_outcomes_are_unchanged(self):
        path = next((self.root / 'vendor/portability').rglob('*.cljc'))
        path.write_bytes(path.read_bytes() + b'\n')
        with self.assertRaisesRegex(ValueError, 'pinned files'):
            oracle.check_libraries(self.root, self.clojure)


class MigrationExamples(unittest.TestCase):
    def test_guide_matches_cases_executed_in_both_stores(self):
        import re
        guide = (oracle.ROOT / 'docs/runtime/core-migration.md').read_text()
        examples = re.findall(r'```clojure\n(.*?)\n;; => (.*?)\n```', guide, re.DOTALL)
        corpus = oracle.read_json(oracle.ROOT / 'tests/oracle/expression-core-cases.json')
        cases = [(case['source'], case['expected']) for case in corpus['cases']
                 if case['id'].startswith('migration-')]
        self.assertTrue(cases)
        self.assertEqual(len(examples), guide.count('```clojure'))
        self.assertCountEqual(examples, cases)


if __name__ == '__main__':
    unittest.main()
