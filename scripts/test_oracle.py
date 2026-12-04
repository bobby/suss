import json
import tempfile
import unittest
from pathlib import Path

import oracle


class OracleTest(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.root = Path(self.directory.name)
        (self.root / 'reader.rs').write_text('include_str!("x-cases.json")')
        self.entry = {'name': 'x', 'corpus': 'x-cases.json', 'readers': ['reader.rs']}
        self.write([{'id': 'one', 'source': '(+ 1 2)'},
                    {'id': 'caught', 'source': '(try (throw (ex-info "m" {})) (catch :default e (ex-message e)))'}])

    def tearDown(self):
        self.directory.cleanup()

    def write(self, cases):
        (self.root / 'x-cases.json').write_text(json.dumps({'cases': cases}))

    def corpus(self):
        return json.loads((self.root / 'x-cases.json').read_text())

    def fake_run(self, clojure, text):
        self.program = text
        return 'one\t3\ncaught\t"m"\n'

    def test_record_fills_expected_and_digest(self):
        self.assertEqual(oracle.record(self.entry, '1.12.6', self.root, self.fake_run), 2)
        corpus = self.corpus()
        self.assertEqual([case['expected'] for case in corpus['cases']], ['3', '"m"'])
        self.assertEqual(corpus['clojure'], '1.12.6')
        self.assertIn('(catch Exception e ', self.program)
        self.assertIn('(catch :default e ', corpus['cases'][1]['source'])
        self.assertIn('(ns oracle.x)', self.program)
        self.assertEqual(oracle.check_entry(self.entry, '1.12.6', self.root), [])

    def test_check_rejects_edited_and_unrecorded_cases(self):
        oracle.record(self.entry, '1.12.6', self.root, self.fake_run)
        corpus = self.corpus()
        corpus['cases'][0]['source'] = '(+ 1 4)'
        corpus['cases'].append({'id': 'new', 'source': '(inc 1)'})
        (self.root / 'x-cases.json').write_text(json.dumps(corpus))
        problems = oracle.check_entry(self.entry, '1.12.6', self.root)
        self.assertIn('new: not recorded', problems)
        self.assertIn('cases changed since recording', problems)

    def test_check_rejects_other_clojure_and_missing_reader(self):
        oracle.record(self.entry, '1.12.6', self.root, self.fake_run)
        (self.root / 'reader.rs').write_text('')
        problems = oracle.check_entry(self.entry, '1.12.7', self.root)
        self.assertTrue(any('manifest says 1.12.7' in problem for problem in problems))
        self.assertIn('reader.rs does not read x-cases.json', problems)

    def test_record_rejects_oracle_errors_and_duplicate_ids(self):
        with self.assertRaises(SystemExit):
            oracle.record(self.entry, '1.12.6', self.root,
                          lambda clojure, text: 'one\t3\ncaught\t[:oracle-error "x" "y"]\n')
        self.write([{'id': 'one', 'source': '1'}, {'id': 'one', 'source': '2'}])
        with self.assertRaises(SystemExit):
            oracle.record(self.entry, '1.12.6', self.root, self.fake_run)

    def test_manifest_corpora_are_current(self):
        manifest = oracle.load_manifest()
        for entry in manifest['corpora']:
            self.assertEqual(oracle.check_entry(entry, manifest['clojure']), [], entry['name'])


if __name__ == '__main__':
    unittest.main()
