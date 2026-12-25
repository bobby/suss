import copy
import json
import re
import unittest

import clojure_test_suite as suite

NUMBER_ONE = {'tag': 'f64', 'bits': '3ff0000000000000'}
NUMBER_TWO = {'tag': 'f64', 'bits': '4000000000000000'}
OPAQUE = {'tag': 'opaque', 'type': 'function', 'reason': 'unsupported'}


def run(assertions, **extra):
    document = {'schema': 2, 'suite': suite.COMMIT, 'upstream': suite.ORACLE_ID,
                'namespaces': ['a.b-test'], 'tests': ['a.b-test/t'], 'skips': [],
                'assertions': assertions, 'reporter-errors': [],
                'summary': {'test': 1, 'pass': len(assertions), 'fail': 0, 'error': 0}}
    document.update(extra)
    return document


def oracle_assertion(ordinal=1, operands=(NUMBER_ONE, NUMBER_ONE), test='a.b-test/t'):
    return {'test': test, 'ordinal': ordinal, 'kind': 'predicate', 'verdict': 'pass',
            'form': '(= 1 1)', 'line': 1, 'column': 1, 'contexts': [], 'operands': list(operands)}


def reference(*assertions):
    return suite.normalize(run(list(assertions)), suite='fixture')


def observed(assertions, namespaces=None, test_failures=(), skips=()):
    return {'schema': 1, 'suite': suite.COMMIT,
            'namespaces': namespaces if namespaces is not None else [{'namespace': 'a.b-test', 'status': 'loaded'}],
            'test-failures': list(test_failures), 'skips': list(skips), 'assertions': assertions}


def suss_predicate(ordinal=1, operands=(NUMBER_ONE, NUMBER_ONE), verdict='pass', head='='):
    return {'test': 'a.b-test/t', 'ordinal': ordinal, 'kind': 'predicate', 'verdict': verdict, 'head': head,
            'result': {'tag': 'bool', 'value': verdict == 'pass'}, 'operands': list(operands)}


class SuiteMatches(unittest.TestCase):
    """Since #335, a JVM long matches only a Suss long of the same value."""

    def test_record_requires_nominal_type_and_all_entries(self):
        record = {'tag': 'record', 'type': 'a.Point', 'entries': [[NUMBER_ONE, NUMBER_TWO], [NUMBER_TWO, NUMBER_ONE]]}
        self.assertTrue(suite.suite_matches(record, dict(record, entries=record['entries'][::-1])))
        for wrong in [dict(record, type='b.Point'), dict(record, tag='map'),
                      dict(record, entries=[[NUMBER_ONE, NUMBER_ONE], [NUMBER_TWO, NUMBER_ONE]])]:
            self.assertFalse(suite.suite_matches(record, wrong))
        self.assertTrue(suite.opaque(dict(record, entries=[[NUMBER_ONE, OPAQUE]])))

    def test_realized_sequences_keep_contents_order_and_shape(self):
        actual = {'tag': 'seq', 'items': [NUMBER_ONE, NUMBER_TWO]}
        for wrong in [dict(actual, tag='vector'), dict(actual, items=[NUMBER_TWO, NUMBER_ONE]),
                      dict(actual, items=[NUMBER_ONE]), dict(actual, items=[NUMBER_ONE, NUMBER_ONE])]:
            self.assertFalse(suite.suite_matches(actual, wrong))

    def test_long_matches_only_an_equal_long(self):
        long_one = {'tag': 'long', 'value': '1'}
        self.assertTrue(suite.suite_matches(long_one, {'tag': 'long', 'value': '1'}))
        self.assertFalse(suite.suite_matches(long_one, {'tag': 'long', 'value': '2'}))
        self.assertFalse(suite.suite_matches(long_one, NUMBER_ONE))
        big = str(2 ** 53 + 1)
        self.assertTrue(suite.suite_matches({'tag': 'long', 'value': big}, {'tag': 'long', 'value': big}))
        self.assertFalse(suite.suite_matches({'tag': 'long', 'value': big}, {'tag': 'f64', 'bits': '4340000000000000'}))

    def test_bigints_match_only_equal_exact_integer_observations(self):
        for value in ['0', '1', '-1', str(2**512+1), str(-(2**512+1))]:
            expected = {'tag': 'bigint', 'value': value}
            self.assertTrue(suite.suite_matches(expected, dict(expected)))
            self.assertFalse(suite.suite_matches(expected, {'tag':'bigint', 'value':str(int(value)+1)}))
            self.assertFalse(suite.suite_matches(expected, {'tag':'long', 'value':value}))
            self.assertFalse(suite.suite_matches(expected, NUMBER_ONE))

    def test_ratio_observations_preserve_the_exact_normalized_pair(self):
        ratio = {'tag':'ratio', 'numerator':'-1', 'denominator':'3'}
        self.assertTrue(suite.suite_matches(ratio, dict(ratio)))
        for other in [dict(ratio, numerator='1'), dict(ratio, denominator='4'),
                      dict(ratio, numerator='-2', denominator='6'), {'tag':'long', 'value':'0'}, NUMBER_ONE]:
            self.assertFalse(suite.suite_matches(ratio, other))
        # Observation comparison does not depend on Python's int-string limit.
        large = {'tag':'bigint', 'value':'1'+'0'*5000}
        self.assertTrue(suite.suite_matches(large, dict(large)))
        self.assertFalse(suite.suite_matches(large, dict(large, value='2'+'0'*5000)))

    def test_decimal_observations_preserve_coefficient_and_preferred_scale(self):
        for coefficient, scale in [('0', 2), ('150', 2), ('-150', 2),
                                   ('1', -2147483648), ('1', 2147483647),
                                   ('1'+'0'*5000, -17)]:
            expected = {'tag':'decimal', 'unscaled':coefficient, 'scale':scale}
            self.assertTrue(suite.suite_matches(expected, dict(expected)))
            for other in [dict(expected, unscaled=coefficient+'0'),
                          dict(expected, scale=scale-1),
                          {'tag':'bigint', 'value':coefficient},
                          {'tag':'long', 'value':'1'}, NUMBER_ONE]:
                self.assertFalse(suite.suite_matches(expected, other))
        # Observations check each operand's actual representation, independently
        # of the user-visible scale-insensitive Decimal equality predicate.
        self.assertFalse(suite.suite_matches(
            {'tag':'decimal', 'unscaled':'10', 'scale':1},
            {'tag':'decimal', 'unscaled':'100', 'scale':2}))

    def test_exact_types_never_match(self):
        for tag in ({'tag': 'bigint', 'value': '1'}, {'tag': 'ratio', 'numerator': '1', 'denominator': '2'},
                    {'tag': 'decimal', 'unscaled': '1', 'scale': 0}):
            self.assertFalse(suite.suite_matches(tag, NUMBER_ONE))
            self.assertFalse(suite.suite_matches(tag, {'tag': 'long', 'value': '1'}))

    def test_nan_maps_and_exception_data_use_the_same_rule(self):
        nan = {'tag': 'f64', 'bits': '7ff8000000000000'}
        self.assertTrue(suite.suite_matches(nan, {'tag': 'f64', 'bits': 'fff8000000000000'}))
        long_one = {'tag': 'long', 'value': '1'}
        long_two = {'tag': 'long', 'value': '2'}
        nil = {'tag': 'nil'}
        self.assertTrue(suite.suite_matches({'tag': 'map', 'entries': [[long_one, long_one]]},
                                            {'tag': 'map', 'entries': [[long_one, long_one]]}))
        info = lambda data: {'tag': 'exception-info', 'data': data, 'message': nil, 'cause': nil}
        self.assertTrue(suite.suite_matches(info({'tag': 'vector', 'items': [long_one]}),
                                            info({'tag': 'vector', 'items': [long_one]})))
        self.assertFalse(suite.suite_matches(info({'tag': 'vector', 'items': [long_one]}),
                                             info({'tag': 'vector', 'items': [long_two]})))

    def test_collections_compare_their_items_with_the_same_rule(self):
        long_one = {'tag': 'long', 'value': '1'}
        self.assertTrue(suite.suite_matches({'tag': 'vector', 'items': [long_one]}, {'tag': 'vector', 'items': [long_one]}))
        self.assertTrue(suite.suite_matches({'tag': 'set', 'items': [long_one]}, {'tag': 'set', 'items': [long_one]}))
        self.assertFalse(suite.suite_matches({'tag': 'vector', 'items': [long_one]}, {'tag': 'vector', 'items': [NUMBER_ONE]}))
        self.assertFalse(suite.suite_matches({'tag': 'vector', 'items': [long_one]}, {'tag': 'seq', 'items': [long_one]}))


class Normalize(unittest.TestCase):
    def test_stable_runs_keep_observations(self):
        result = reference(oracle_assertion())
        entry = result['assertions'][0]
        self.assertEqual((entry['id'], entry['deterministic'], entry['operands']),
                         ('a.b-test/t#1', True, [NUMBER_ONE, NUMBER_ONE]))

    def test_unreviewed_nondeterminism_is_rejected(self):
        first = run([oracle_assertion()])
        second = run([oracle_assertion(operands=(NUMBER_ONE, NUMBER_TWO))])
        with self.assertRaisesRegex(ValueError, 'unreviewed nondeterministic'):
            suite.normalize(first, second, suite='fixture')

    def test_reviewed_randomized_assertions_keep_only_verdicts(self):
        test = 'clojure.core-test.shuffle/test-shuffle'
        first = run([oracle_assertion(test=test)])
        second = run([oracle_assertion(test=test, operands=(NUMBER_ONE, NUMBER_TWO))])
        entry = suite.normalize(first, second, suite='fixture')['assertions'][0]
        self.assertFalse(entry['deterministic'])
        self.assertNotIn('operands', entry)

    def test_oracle_failures_are_rejected(self):
        with self.assertRaisesRegex(ValueError, 'must pass every assertion'):
            suite.normalize(run([oracle_assertion()], summary={'test': 1, 'pass': 0, 'fail': 1, 'error': 0}),
                            suite='fixture')

    def test_gensym_counters_are_canonical(self):
        entry = dict(oracle_assertion(), form='(every? (fn* [p1__22266#] (pos? p1__22266#)) x)')
        self.assertEqual(reference(entry)['assertions'][0]['form'], '(every? (fn* [p1__N#] (pos? p1__N#)) x)')
        other = dict(entry, form='(every? (fn* [p1__22978#] (pos? p1__22978#)) x)')
        self.assertEqual(suite.normalize(run([entry]), run([other]), suite='fixture')['assertions'][0]['form'],
                         '(every? (fn* [p1__N#] (pos? p1__N#)) x)')

    def test_reporter_errors_and_incomplete_runs_are_rejected(self):
        with self.assertRaisesRegex(ValueError, 'reporter failed'):
            suite.normalize(run([], **{'reporter-errors': [{'error': 'boom'}]}), suite='fixture')
        with self.assertRaisesRegex(ValueError, 'incomplete'):
            suite.normalize(run([oracle_assertion()], summary=None), suite='fixture')

    def test_runs_must_agree_on_assertion_order(self):
        with self.assertRaisesRegex(ValueError, 'assertion order'):
            suite.normalize(run([oracle_assertion()]), run([oracle_assertion(ordinal=2)]), suite='fixture')


class Decide(unittest.TestCase):
    def test_only_jvm_num_sites_require_checker_projections(self):
        default = json.loads((suite.ROOT / 'results/m12-numeric-source-bodies/num-selected-primary/reference.json').read_text())
        selection = default['feature-selection']
        primary = {r['id']: r for r in suite.pinned_reference()['assertions']}
        for row in default['assertions'][:4]:
            jvm = primary[row['id']]
            suite.validate_projection(jvm)
            suite.validate_projection(row, selection)
            with self.assertRaisesRegex(ValueError, 'projection'):
                suite.validate_projection(row)
            with self.assertRaisesRegex(ValueError, 'projection'):
                suite.validate_projection(jvm, selection)

    def test_portable_projection_checks_site_and_independent_operands(self):
        test = 'clojure.core-test.num/test-num'
        expected = dict(oracle_assertion(test=test), id=test + '#3', deterministic=True,
                        contexts=['positive cases', 'doubles'], form='(.isDouble checker d)',
                        projection={'head': '=', 'operands': [NUMBER_ONE, NUMBER_ONE]})
        self.assertEqual(suite.decide(expected, suss_predicate()), (None, False))
        for wrong in [NUMBER_TWO, {'tag': 'long', 'value': '1'}, OPAQUE]:
            self.assertIsNotNone(suite.decide(expected, suss_predicate(operands=[NUMBER_ONE, wrong]))[0])
        self.assertIsNotNone(suite.decide(expected, suss_predicate(head='=='))[0])
        for changed in [dict(expected, id=test + '#1'), dict(expected, contexts=['other']),
                        dict(expected, form='(.isDouble checker D)'), dict(expected, projection=None)]:
            with self.assertRaisesRegex(ValueError, 'projection'):
                suite.decide(changed, suss_predicate())

    def setUp(self):
        self.expected = reference(oracle_assertion())['assertions'][0]

    def test_matching_operands_pass(self):
        self.assertEqual(suite.decide(self.expected, suss_predicate()), (None, False))

    def test_different_operand_fails_even_when_guest_passes(self):
        self.assertEqual(suite.decide(self.expected, suss_predicate(operands=(NUMBER_ONE, NUMBER_TWO))),
                         ('observation:value', False))

    def test_unordered_set_drop_checks_only_the_asserted_truthy_result(self):
        expected = dict(self.expected,
                        id='clojure.core-test.drop/test-drop#12',
                        form='(doall (drop 1 #{:c :b :a}))',
                        operands=[NUMBER_ONE])
        self.assertEqual(suite.decide(expected, suss_predicate(operands=(NUMBER_TWO,), head='doall')),
                         (None, True))
        self.assertEqual(suite.decide(dict(expected, id='another/test#1'),
                                      suss_predicate(operands=(NUMBER_TWO,), head='doall')),
                         ('observation:value', False))
        # A shifted ordinal names a different assertion, which must not be
        # judged by verdict alone.
        with self.assertRaisesRegex(ValueError, 'no longer names its assertion'):
            suite.decide(dict(expected, form='(= 1 1)'), suss_predicate(head='='))

    def test_guest_failure_is_a_failure(self):
        self.assertEqual(suite.decide(self.expected, suss_predicate(verdict='fail')), ('verdict:fail', False))

    def test_opaque_oracle_operand_is_guest_judged(self):
        expected = reference(oracle_assertion(operands=(OPAQUE,)))['assertions'][0]
        self.assertEqual(suite.decide(expected, suss_predicate(operands=(OPAQUE,))), (None, True))

    def test_undecodable_suss_operand_never_passes(self):
        self.assertEqual(suite.decide(self.expected, suss_predicate(operands=(NUMBER_ONE, OPAQUE))),
                         ('observation:undecodable', False))

    def test_oracle_value_kind_uses_suss_predicate_result(self):
        expected = dict(self.expected, kind='value', value={'tag': 'bool', 'value': True})
        del expected['operands']
        self.assertEqual(suite.decide(expected, suss_predicate()), (None, False))

    def test_head_mismatch_fails_even_with_matching_operands(self):
        self.assertEqual(suite.decide(self.expected, suss_predicate(head='not=')), ('head:not=', False))

    def test_kind_and_thrown_mismatches_fail(self):
        thrown = dict(self.expected, kind='thrown', threw=True)
        actual = {'kind': 'thrown', 'verdict': 'pass', 'threw': False, 'head': '='}
        self.assertEqual(suite.decide(thrown, actual), ('observation:threw', False))
        self.assertEqual(suite.decide(thrown, suss_predicate()), ('kind:predicate', False))


class Compare(unittest.TestCase):
    def setUp(self):
        self.reference = reference(oracle_assertion(1), oracle_assertion(2))

    def test_each_difference_needs_one_decision_or_issue(self):
        _, failures = suite.compare(self.reference, observed([suss_predicate(1)]))
        self.assertEqual(suite.divergent_counts(failures), {'a.b-test/t': '1/2'})
        group = dict(assertions=list(failures['assertions']), tests=[], namespaces=[],
                     summary='Divergent paths', reference='https://github.com/bobby/suss/issues/794')
        suite.verify_differences([group], failures)
        for groups in ([], [group, group], [dict(group, reference='TODO')],
                       [dict(group, tests=['stale'])], [dict(group, summary='')]):
            with self.assertRaises(ValueError):
                suite.verify_differences(groups, failures)

    def test_all_passing(self):
        counts, failures = suite.compare(self.reference, observed([suss_predicate(1), suss_predicate(2)]))
        self.assertEqual((counts['pass'], counts['guest-judged'], counts['fail']), (2, 0, 0))
        self.assertEqual(failures['assertions'], {})

    def test_verdict_only_passes_are_not_counted_as_host_decided(self):
        reference = suite.normalize(run([oracle_assertion(operands=(OPAQUE,))]), suite='fixture')
        counts, _ = suite.compare(reference, observed([suss_predicate(1, operands=(OPAQUE,))]))
        self.assertEqual((counts['pass'], counts['guest-judged']), (0, 1))

    def test_count_divergence_fails_the_whole_test(self):
        # One assertion missing mid-test: ordinal 2 would otherwise be compared
        # against the oracle's second assertion with identical operands.
        counts, failures = suite.compare(self.reference, observed([suss_predicate(1)]))
        self.assertEqual(failures['assertions'], {'a.b-test/t#1': 'count:1/2', 'a.b-test/t#2': 'count:1/2'})
        self.assertEqual((counts['pass'], counts['fail']), (0, 2))

    def test_failed_namespace_accounts_for_all_assertions(self):
        failed = [{'namespace': 'a.b-test', 'status': 'failure', 'stage': 'compile', 'diagnostic': 'x'}]
        counts, failures = suite.compare(self.reference, observed([], namespaces=failed))
        self.assertEqual((counts['fail'], counts['not-executed'], counts['namespaces-failed']), (0, 2, 1))
        self.assertEqual(suite.unexecuted_by_cause(self.reference, failures), {'a.b-test (compile)': 2})
        self.assertEqual(failures['assertions'], {})
        self.assertEqual(failures['namespaces'], {'a.b-test': {'stage': 'compile', 'diagnostic': 'x'}})

    def test_missing_assertions_name_the_test_failure(self):
        test_failure = [{'test': 'a.b-test/t', 'stage': 'trap', 'diagnostic': 'fuel'}]
        counts, failures = suite.compare(self.reference, observed([suss_predicate(1)], test_failures=test_failure))
        # The assertions before the trap may already have diverged, so a short
        # record never passes; the unreached assertion names the test failure.
        self.assertEqual(failures['assertions'], {'a.b-test/t#1': 'count:1/2', 'a.b-test/t#2': 'test:trap'})
        self.assertEqual((counts['pass'], counts['fail'], counts['not-executed']), (0, 1, 1))
        self.assertEqual(suite.unexecuted_by_cause(self.reference, failures), {'a.b-test/t (test:trap)': 1})

    def test_unexpected_assertions_and_skips_are_failures(self):
        skip = {'namespace': 'a.b-test', 'symbol': 'x', 'test': None, 'phase': 'load'}
        counts, failures = suite.compare(
            self.reference, observed([suss_predicate(1), suss_predicate(2), suss_predicate(3)], skips=[skip]))
        self.assertEqual(failures['assertions'], {'a.b-test/t#1': 'count:3/2', 'a.b-test/t#2': 'count:3/2',
                                                  'a.b-test/t#3': 'unexpected-assertion'})
        self.assertEqual(failures['skip-mismatches'], [['a.b-test', 'x', None, 1]])
        self.assertEqual(counts['fail'], 4)

    def test_skips_compare_as_multisets(self):
        skip = {'namespace': 'a.b-test', 'symbol': 'future', 'test': 'a.b-test/t', 'phase': 'run'}
        reference = suite.normalize(run([oracle_assertion(1), oracle_assertion(2)], skips=[skip, skip]),
                                    suite='fixture')
        counts, failures = suite.compare(reference, observed([suss_predicate(1), suss_predicate(2)], skips=[skip]))
        self.assertEqual(failures['skip-mismatches'], [['a.b-test', 'future', 'a.b-test/t', 1]])
        self.assertEqual((counts['skipped'], counts['fail']), (1, 1))

    def test_namespace_coverage_and_duplicates_are_rejected(self):
        for namespaces in ([{'namespace': 'other', 'status': 'loaded'}], []):
            with self.assertRaisesRegex(ValueError, 'every suite namespace'):
                suite.compare(self.reference, observed([], namespaces=namespaces))
        with self.assertRaisesRegex(ValueError, 'duplicate'):
            suite.compare(self.reference, observed([suss_predicate(1), suss_predicate(1)]))


class HarnessData(unittest.TestCase):
    def test_suite_namespace_munging(self):
        expected = {'conj': 'conj', 'not=': 'not-eq', '<=': 'lt-eq', '-': 'minus', "+'": 'plus-squote',
                    'conj!': 'conj-bang', 'any?': 'any-qmark', '/': 'slash', 'pos-int?': 'pos-int-qmark'}
        for symbol, name in expected.items():
            with self.subTest(symbol=symbol):
                self.assertEqual(suite.suite_namespace(symbol), name)
                self.assertIn(f'clojure.core-test.{name}', suite.namespaces())

    def test_legacy_overlap_is_current(self):
        self.assertEqual(json.loads(suite.LEGACY_OVERLAP.read_text()), suite.legacy_overlap())

    def test_every_js_reference_is_classified(self):
        self.assertEqual(suite.verify_interop(), len(suite.interop_occurrences()))

    def test_non_function_heads_match_inventory(self):
        inventory = (suite.ROOT / 'docs/compatibility/cljs-core.edn').read_text()
        macros = set(re.findall(r':name "([^"]+)" :phase :macro :kind :defmacro', inventory))
        functions = set(re.findall(r':name "([^"]+)" :phase :runtime :kind :(?:defn|def)\b', inventory))
        specials = set('if def fn* do let* loop* letfn* throw try recur new set! ns deftype* '
                       'defrecord* . js* & quote case* var ns*'.split())
        source = (suite.HARNESS / 'suss/suss/harness/test_macros.cljc').read_text()
        embedded = re.search(r"\(def non-functions\s+'#\{(.*?)\}\)", source, re.S)[1].split()
        self.assertEqual(sorted(embedded), sorted(specials | (macros - functions) | {'instance?'}))

    def test_vendored_lock_and_namespaces(self):
        suite.verify(__import__('json').loads(suite.LOCK.read_text()))
        self.assertEqual(len(suite.namespaces()), 248)
        self.assertNotIn(suite.PORTABILITY, suite.namespaces())


if __name__ == '__main__':
    unittest.main()
