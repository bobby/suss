import unittest
from cljs_inventory import PIN
from cljs_reviews import validate


IDENTITY = 'runtime:f:1'
HASH = 'a' * 64
RECORDS = [{'id': IDENTITY, 'sha256': HASH, 'kind': 'defn'}]
REVIEW = f'''{{:source-sha256 "{HASH}" :visibility :public
 :arities {{:fixed [1 2] :variadic-min nil}} :dependencies ["cljs.core/seq"]
 :classification :portable :rationale "portable source form"
 :status :unimplemented :adaptation-path nil :alternative nil :tests []}}'''


def overlay(review=REVIEW, identity=IDENTITY):
    return f'{{:schema 1 :upstream-commit "{PIN}" :reviews {{"{identity}" {review}}}}}'


class ReviewOverlayTests(unittest.TestCase):
    def test_empty_overlay_keeps_unreviewed_declarations_unassessed(self):
        source = f'{{:schema 1 :upstream-commit "{PIN}" :reviews {{}}}}'
        self.assertEqual(validate(source, RECORDS), (0, 1))

    def test_valid_review_and_noncallable_arities(self):
        self.assertEqual(validate(overlay(), RECORDS), (1, 0))
        self.assertEqual(validate(overlay(REVIEW.replace('{:fixed [1 2] :variadic-min nil}', 'nil')), [dict(RECORDS[0], kind='def')]), (1, 0))

    def test_stale_commit_hash_and_unknown_declaration_fail(self):
        for source in (overlay().replace(PIN, 'b' * 40), overlay().replace(HASH, 'b' * 64), overlay(identity='runtime:unknown:1')):
            with self.subTest(source=source), self.assertRaises(ValueError):
                validate(source, RECORDS)

    def test_duplicate_entries_and_fields_fail(self):
        sources = [overlay().replace(':tests []', ':tests [] :tests []'),
                   f'{{:schema 1 :upstream-commit "{PIN}" :reviews {{"{IDENTITY}" {REVIEW} "{IDENTITY}" {REVIEW}}}}}']
        for source in sources:
            with self.subTest(source=source), self.assertRaises(ValueError):
                validate(source, RECORDS)

    def test_missing_unknown_and_malformed_fields_fail(self):
        for bad in (REVIEW.replace(':rationale "portable source form"', ''), REVIEW.replace(':tests []', ':test []'), REVIEW.replace(':dependencies ["cljs.core/seq"]', ':dependencies "seq"'), REVIEW.replace(':visibility :public', ':visibility :maybe'), REVIEW.replace(':visibility :public', ':visibility []'), REVIEW.replace(':classification :portable', ':classification ":portable"')):
            with self.subTest(review=bad), self.assertRaises(ValueError):
                validate(overlay(bad), RECORDS)

    def test_invalid_arities_fail(self):
        for arities in ('nil', '{:fixed [2 1] :variadic-min nil}', '{:fixed [1 1] :variadic-min nil}', '{:fixed [true] :variadic-min nil}', '{:fixed [] :variadic-min nil}', '{:fixed [1] :variadic-min "one"}'):
            with self.subTest(arities=arities), self.assertRaises(ValueError):
                validate(overlay(REVIEW.replace('{:fixed [1 2] :variadic-min nil}', arities)), RECORDS)

    def test_adaptation_implementation_and_exclusion_require_evidence(self):
        for review in (REVIEW.replace(':classification :portable', ':classification :adapted'), REVIEW.replace(':status :unimplemented', ':status :implemented'), REVIEW.replace(':status :unimplemented', ':status :excluded')):
            with self.subTest(review=review), self.assertRaises(ValueError):
                validate(overlay(review), RECORDS)
        review = REVIEW.replace(':classification :portable', ':classification :host-specific').replace(':status :unimplemented', ':status :excluded').replace(':alternative nil', ':alternative "Use an explicit typed host binding"')
        self.assertEqual(validate(overlay(review), RECORDS), (1, 0))

    def test_code_and_trailing_data_are_rejected(self):
        for source in (overlay() + ' nil', overlay(REVIEW.replace(':tests []', ':tests (run-tests)')), overlay(REVIEW.replace(':tests []', ':tests #js []'))):
            with self.subTest(source=source), self.assertRaises(ValueError):
                validate(source, RECORDS)



class SuiteReferenceTests(unittest.TestCase):
    def test_reviews_cite_existing_suite_tests_and_assertions(self):
        ids = {'clojure.core-test.conj/test-conj', 'clojure.core-test.conj/test-conj#3'}
        for cited in sorted(ids):
            with self.subTest(cited=cited):
                review = REVIEW.replace(':tests []', f':tests ["clojure-test-suite:{cited}"]')
                self.assertEqual(validate(overlay(review), RECORDS, ids), (1, 0))
        review = REVIEW.replace(':tests []', ':tests ["clojure-test-suite:clojure.core-test.conj/test-conj#999"]')
        with self.assertRaisesRegex(ValueError, 'unknown clojure-test-suite'):
            validate(overlay(review), RECORDS, ids)

    def test_checked_in_reference_provides_citable_ids(self):
        from cljs_reviews import suite_identities
        ids = suite_identities()
        self.assertIn('clojure.core-test.conj/test-conj', ids)
        self.assertIn('clojure.core-test.conj/test-conj#1', ids)



class PublicEvidenceTests(unittest.TestCase):
    def shape(self, kind, source):
        from cljs_inventory import Scanner
        from cljs_reviews import declaration_shape, printable
        return printable(list(declaration_shape(kind, Scanner(source).all()[0], source)))

    def test_overloads_variadics_and_visibility(self):
        public, arities, members = self.shape(
            'defn', '(defn ^:private f "doc" {:added "1"} ([x] x) ([x y & more] more))')
        self.assertFalse(public)
        self.assertEqual(arities, {'fixed': [1], 'variadic-min': 2})
        self.assertEqual(members, {})

    def test_protocol_and_type_members(self):
        _, _, methods = self.shape('defprotocol', '(defprotocol P (-f [v] [v x] "doc"))')
        self.assertEqual(methods['-f']['fixed'], [1, 2])
        _, _, constructors = self.shape('deftype', '(deftype Foo [a ^:mutable b])')
        self.assertEqual(constructors['->Foo']['fixed'], [2])

    def test_moved_evidence_and_missing_test_names_fail(self):
        from cljs_reviews import check_reference
        import tempfile
        from pathlib import Path
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'tests.rs').write_text('fn example() {}')
            check_reference('tests.rs::example', root)
            for stale in ['missing.rs', 'tests.rs::old', '../outside.rs']:
                with self.subTest(stale=stale), self.assertRaises(ValueError):
                    check_reference(stale, root)


class RuntimeExposureTests(unittest.TestCase):
    def test_executed_export_cases_cover_the_public_runtime_inventory(self):
        import json
        from cljs_inventory import ROOT, Scanner, inventory_records
        from cljs_reviews import keyword, public_report
        source = (ROOT / 'docs/compatibility/reviews.edn').read_text()
        entries = public_report(source, inventory_records())
        expected = set()
        for entry in entries:
            if entry['phase'] == 'runtime' and entry['status'] != keyword('excluded'):
                expected.add(entry['name'])
                expected.update(entry['members'])

        corpus = json.loads((ROOT / 'tests/oracle/core-import-cases.json').read_text())
        observed = set()
        for case in corpus['cases']:
            if not case['id'].startswith('coverage-export-'):
                continue
            # Resolve every name in value position in the existing two-store
            # corpus. Keep this check independent of the grouping and ordering.
            (form,) = Scanner(case['source']).all()
            length, array = form.children
            self.assertEqual(length.text, 'alength')
            self.assertEqual(array.children[0].text, 'array')
            self.assertEqual(str(len(array.children) - 1), case['expected'])
            observed.update(item.text for item in array.children[1:])
        self.assertEqual(expected, observed)


class LibraryReviewTests(unittest.TestCase):
    def test_library_publics_and_executed_caller_arities(self):
        import json
        from cljs_inventory import ROOT, Scanner, bare
        from cljs_reviews import printable, signature

        inventory = ROOT / 'docs/compatibility/library-publics.edn'
        cases = json.loads((ROOT / 'tests/oracle/expression-core-cases.json').read_text())
        sources = {row['id']: row['source'] for row in cases['cases']}
        expected = {}
        for row in Scanner(inventory.read_text()).all():
            library, name, args = row.children
            key = (library.text, name.text)
            self.assertNotIn(key, expected)
            expected[key] = None if args.text == 'nil' else printable(signature(args.children))

        def declarations(source):
            for form in Scanner(source).all():
                kind, target, *body = form.children
                if kind.text in ('ns', 'extend-type') or ':private' in source[target.start:target.end]:
                    continue
                name = bare(target).text
                if kind.text == 'defprotocol':
                    yield name, None
                    for method in body:
                        method_name, *params = method.children
                        yield method_name.text, params
                elif kind.text == 'deftype':
                    yield '->' + name, [body[0]]
                elif kind.text == 'defmacro':
                    yield name, [body[0]]
                else:
                    self.assertEqual(kind.text, 'def')
                    value, = body
                    if value.kind == 'atom':
                        yield name, None
                        continue
                    self.assertEqual(value.children[0].text, 'fn')
                    methods = value.children[1:]
                    if methods[0].kind == 'atom':
                        methods = methods[1:]
                    yield name, ([methods[0]] if methods[0].kind == 'vector'
                                 else [m.children[0] for m in methods])

        actual = {}
        aliases = {'string': 'string', 'set': 'sets', 'walk': 'walk', 'zip': 'zip',
                   'data': 'data', 'math': 'math', 'reducers': 'r', 'template': 'tmpl'}
        for library, alias in aliases.items():
            path = ROOT / f'crates/suss-compile/src/portable/stdlib/clojure-{library}.sus'
            source = path.read_text()
            if library == 'template':
                source += path.with_name('clojure-template-macros.sus').read_text()
            for name, params in declarations(source):
                self.assertNotIn((library, name), actual)
                case = sources[f'library-{library}-{name}']
                if params is None:
                    self.assertIn(f'{alias}/{name}', case)
                    actual[library, name] = None
                    continue
                shape = printable(signature(params))
                actual[library, name] = shape
                pending = Scanner(case).all()
                calls = set()
                while pending:
                    item = pending.pop()
                    if item.kind == 'list' and item.children and item.children[0].text == f'{alias}/{name}':
                        calls.add(len(item.children) - 1)
                    pending.extend(item.children)
                self.assertTrue(set(shape['fixed']) <= calls, name)
                if shape['variadic-min'] is not None:
                    self.assertGreater(max(calls), shape['variadic-min'], name)
        self.assertEqual(expected, actual)


class JvmPublics(unittest.TestCase):
    def test_pinned_snapshot_and_exclusion_contract(self):
        import json
        from copy import deepcopy
        from cljs_reviews import JVM_INVENTORY, jvm_report
        source = json.loads(JVM_INVENTORY.read_text())
        # Model the shared surface with both a declaration and a member.
        reviewed = {name for group in source['groups'] for name in group['names']}
        shared = sorted(set(source['public']) - reviewed)
        rows = [dict(name=shared[0], members=dict.fromkeys(shared[1:]))]
        self.assertEqual(reviewed, {row['name'] for row in jvm_report(rows, source)})
        for problem in ['snapshot', 'missing', 'duplicate', 'alternative', 'rationale']:
            bad = deepcopy(source)
            if problem == 'snapshot':
                bad['public'].pop()
            elif problem == 'missing':
                bad['groups'].pop()
            elif problem == 'duplicate':
                bad['groups'].append(bad['groups'][0])
            else:
                next(group for group in bad['groups'] if 'rationale' in group)[problem] = ''
            with self.subTest(problem=problem), self.assertRaises(ValueError):
                jvm_report(rows, bad)


class PublicCoverage(unittest.TestCase):
    def test_report_retains_both_phases_and_every_alternative(self):
        from cljs_reviews import compatibility_page
        rows = [dict(status='excluded', phase=phase, name=name, rationale='Requires a host',
                     alternative='Use imports') for phase, name in
                [('macro', 'shared'), ('runtime', 'shared'), ('runtime', 'other')]]
        jvm = [dict(status='excluded', name='jvm-only', rationale='Requires Java',
                    alternative='Use an adapter'),
               dict(status='implemented', name='portable', behavior='Works in both phases')]
        page = compatibility_page(rows, jvm, [])
        self.assertEqual(page.count('`shared`'), 2)
        self.assertEqual(page.count('Use imports'), 2)
        for value in ['`other`', '`jvm-only`', 'Use an adapter', '`portable`', 'Works in both phases']:
            self.assertIn(value, page)

    def test_partial_and_unimplemented_public_rows_fail(self):
        from cljs_reviews import public_status, keyword
        for status in ('in-progress', 'unimplemented'):
            with self.subTest(status=status), self.assertRaisesRegex(ValueError, 'not implemented'):
                public_status({'status': keyword(status)}, IDENTITY)

    def test_method_declarations_and_thread_steps_are_not_direct_calls(self):
        from cljs_reviews import verify_call
        for form in ('(-> 3 (* 5))', '(cond-> 3 true (* 5))', '(some->> 3 (* 5))'):
            with self.assertRaises(ValueError):
                verify_call(form, '*', '1', 'fixture')
        declaration = '(reify P (-method [this x] (identity x)))'
        with self.assertRaises(ValueError):
            verify_call(declaration, '-method', '2', 'fixture')
        verify_call(declaration, 'identity', '1', 'fixture')

    def test_invoke_evidence_matches_receiver_and_arguments(self):
        from cljs_reviews import verify_call
        source = '(let [f (reify IFn (-invoke [this x] x) (-invoke [this] nil))] [(f 1) (f 1 2)])'
        verify_call(source, '-invoke', '2', 'fixture')
        for n in ('1', '3'):
            with self.assertRaisesRegex(ValueError, 'no -invoke'):
                verify_call(source, '-invoke', n, 'fixture')

    def test_arity_references_reject_rust_helpers_and_unrelated_tests(self):
        from cljs_reviews import verify_rust_test
        import tempfile
        from pathlib import Path
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / 'case.rs').write_text('fn helper() {}\n#[test]\nfn check() { eval("(work)"); }\n')
            verify_rust_test('work', '0', 'case.rs::check', root)
            with self.assertRaisesRegex(ValueError, 'expected a named Rust test'):
                verify_rust_test('work', '0', 'case.rs::helper', root)
            with self.assertRaisesRegex(ValueError, 'no unrelated evidence'):
                verify_rust_test('unrelated', '0', 'case.rs::check', root)

    def test_arity_evidence_requires_a_real_case_and_matching_call(self):
        from cljs_reviews import keyword, verify_arity_evidence
        import json
        from pathlib import Path
        import tempfile

        shape = {keyword('fixed'): [1], keyword('variadic-min'): 1}
        row = dict(name='P', status=keyword('implemented'), arities=None, members={'f': shape})
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cases = [{'id': 'one', 'source': "(f x) '(f x y) #_(f x y)"},
                     {'id': 'more', 'source': '(clojure.core/f x y)'},
                     {'id': 'error', 'source': '(f x y)', 'threw': 'error'}]
            (root / 'cases.json').write_text(json.dumps(dict(cases=cases)))
            one, more = 'cases.json#one', 'cases.json#more'
            verify_arity_evidence([row], {'f': {'1': one, '1+': more}}, root)
            for bad in ({'1': one}, {'1': one, '1+': one}, {'1': one, '1+': 'cases.json#missing'},
                        {'1': one, '1+': 'cases.json#error'}, {'1': one, '1+': more, '2': more}):
                with self.subTest(bad=bad), self.assertRaises(ValueError):
                    verify_arity_evidence([row], {'f': bad}, root)


if __name__ == '__main__':
    unittest.main()
