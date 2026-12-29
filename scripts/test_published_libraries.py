import json
import unittest

import published_libraries as published


class PublishedLibraries(unittest.TestCase):
    def test_test_file_edits(self):
        text = '(ns a (:require [b :as c]))\n(is (thrown? X 1))\n(run)\n'
        self.assertEqual(
            published.adapt(text, {'ns': '(ns z)', 'replace': {'X': ':default'}, 'stop-before': '(run)'}),
            '(ns z)\n(is (thrown? :default 1))\n')
        with self.assertRaises(ValueError):
            published.adapt(text, {'replace': {'absent': ''}})

    def test_summary_names_each_failed_test_once(self):
        output = 'FAIL in a/b: {}\nERROR in a/b: {}\nERROR in a/c: {}\nRan 3 tests containing 5 assertions.\n'
        self.assertEqual(published.summarize(output), (['a/b', 'a/c'], [3, 5]))
        self.assertEqual(published.summarize('stopped early'), ([], None))

    def test_compatibility_page_lists_each_library(self):
        page = (published.ROOT / 'website/src/compatibility.md').read_text()
        rows = {line.split('|')[1].strip(): line for line in page.splitlines() if line.startswith('| `')}
        for library in json.loads(published.LOCK.read_text())['libraries']:
            row = rows[f"`{library['library']}` {library['version']}"]
            ran, left_out = library['ran'][0], library.get('left-out', {})
            self.assertIn(f'{ran - len(left_out)} of {ran} pass' if left_out else f'All {ran} pass', row)
            for namespace in library['namespaces']:
                self.assertIn(f'`{namespace}`', row)
            for name in left_out:
                self.assertIn(f"`{name.split('/')[1]}`", page)
            for file in library['tests']['files'].values():
                self.assertTrue(file.get('edits', {'why': 1}).get('why'))


if __name__ == '__main__':
    unittest.main()
