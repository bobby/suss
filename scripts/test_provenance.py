"""Whole declaration expansion guards for the retained sorted source group."""
from copy import deepcopy
from core_import import digest
import copy
import hashlib
import re
import json
import unittest
from unittest.mock import patch
import provenance
from provenance import (verify_factory_adaptations, verify_label_adaptations,
                        verify_named_property_abi_adaptation, verify_public_adaptations)
from pathlib import Path
from cljs_inventory import Scanner
from sorted_tree_adaptations import lower_definition

ROOT = Path(__file__).resolve().parents[1]

class BootstrapLedgerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        folder = provenance.ROOT / 'docs/compatibility/bootstrap'
        cls.source = (folder / 'exact-integers.sus').read_text()
        cls.ledger = json.loads((folder / 'clojure-assert.json').read_text())
        cls.hashes = provenance.bootstrap_hashes(cls.source)

    def test_only_selected_declarations_are_pinned(self):
        self.assertEqual(provenance.bootstrap_hashes('(def unrelated nil)\n' + self.source), self.hashes)
        altered = self.source.replace('(def ^:dynamic *assert* true)', '(def ^:dynamic *assert* false)')
        with self.assertRaisesRegex(ValueError, 'changed bootstrap form'):
            provenance.verify_bootstrap_ledger('assert', self.ledger, provenance.bootstrap_hashes(altered))
        for text in [self.source.replace('*assert*', '*other*'), self.source + '\n(def *assert* true)']:
            with self.assertRaisesRegex(ValueError, 'bootstrap declaration'):
                provenance.bootstrap_hashes(text)

    def test_evidence_is_checked_and_development_files_are_rejected(self):
        for file, reason in [
            ('docs/compatibility/bootstrap/assert.sus', 'changed evidence'),
            ('results/missing-bootstrap-input', 'unexpected evidence paths'),
            ('crates/suss-compile/src/portable_core_macros.rs', 'unexpected development file'),
            ('scripts/provenance.py', 'unexpected development file'),
        ]:
            ledger = deepcopy(self.ledger)
            ledger['files'][file] = '0' * 64
            with self.subTest(file=file), self.assertRaisesRegex(ValueError, reason):
                provenance.verify_bootstrap_ledger('assert', ledger, self.hashes)


    def test_cannot_drop_evidence_or_restore_old_implementation_hashes(self):
        for group, file in (
            ('assert', 'docs/compatibility/bootstrap/assert.sus'),
            ('case-hash', 'results/m12-case-dispatch/clojure-case-primary-source.json'),
        ):
            ledger = provenance.read(f'docs/compatibility/bootstrap/clojure-{group}.json')
            del ledger['files'][file]
            with self.assertRaisesRegex(ValueError, 'unexpected evidence paths'):
                provenance.verify_bootstrap_ledger(group, ledger, self.hashes)
        ledger = provenance.read('docs/compatibility/bootstrap/clojure-num.json')
        ledger['inline_implementation'] = {'crates/suss-compile/src/portable/hir.rs': '0' * 64}
        with self.assertRaisesRegex(ValueError, 'unexpected development file'):
            provenance.verify_bootstrap_ledger('num', ledger, self.hashes)


class WholeDefinitionTests(unittest.TestCase):
    def test_original_documentation_signatures_and_bodies_survive(self):
        receipt = json.loads((ROOT/'docs/compatibility/sorted-tree-collections/provenance.json').read_text())
        count = 0
        for entry in receipt['forms']:
            raw = (ROOT/entry['retained']).read_text().rstrip('\n')
            original = Scanner(raw).all()[0]
            if original.children[0].text not in ('defn', 'defn-'):
                continue
            count += 1
            lowered = lower_definition(raw, entry['name'])
            top = Scanner(lowered).all()[0]
            self.assertEqual(top.children[0].text, 'def')
            self.assertEqual(top.children[-1].children[0].text, 'fn')
            position = 2
            if original.children[position].kind == 'string':
                doc = original.children[position]
                self.assertIn(':doc '+raw[doc.start:doc.end], lowered)
                position += 1
            expected = raw[original.children[position].start:original.end-1]
            fn = top.children[-1]
            actual = lowered[fn.children[1].start:fn.end-1]
            self.assertEqual(actual, expected, entry['name'])
            self.assertEqual(':private true' in lowered, original.children[0].text == 'defn-')
            self.assertIn(':arglists', lowered)
        self.assertEqual(count, 23)

    def test_unreviewed_attribute_shapes_are_rejected(self):
        for source in ['(defn x {:added true} [a] a)',
                       '(defn ^:dynamic x [a] a)',
                       '(defn x ([a] a) {:added true})',
                       '(defn x)']:
            with self.assertRaises(ValueError):
                lower_definition(source, 'x')

class ProvenanceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.entry = provenance.read('docs/compatibility/sorted-tree-nodes/provenance.json')['forms'][0]
        cls.raw = provenance.original(cls.entry)

    def test_missing_or_changed_retained_source(self):
        for path in ['docs/compatibility/not-a-retained-file', 'README.md']:
            with self.subTest(path=path), self.assertRaisesRegex(ValueError, 'repository file|wrong retained'):
                provenance.original(dict(self.entry, retained=path))

    def test_changed_upstream_range_or_hash(self):
        for changes in [{'end-line': 1}, {'sha256': '0' * 64}]:
            with self.subTest(changes=changes), self.assertRaisesRegex(ValueError, 'wrong source'):
                provenance.original({**self.entry, **changes})

    def test_changed_body_is_rejected_even_if_digest_is_updated(self):
        entry = dict(self.entry)
        changed = provenance.read(entry['patch'])
        changed['replacement'] = '(def balance-left nil)'
        entry['adapted-form-sha256'] = provenance.digest(changed['replacement'].encode())
        with patch.object(provenance, 'read', return_value=changed):
            with self.assertRaisesRegex(ValueError, 'unexpected adaptation'):
                provenance.check_adaptation('sorted-tree-nodes', entry, self.raw, {entry['id']: entry})

    def test_same_count_substitution_is_rejected(self):
        group = 'sorted-comparator-prerequisites'
        ledger = provenance.read(f'docs/compatibility/{group}/provenance.json')
        ledger['forms'][0] = self.entry
        with patch.object(provenance, 'read', return_value=ledger):
            with self.assertRaisesRegex(ValueError, 'missing or duplicate forms'):
                provenance.verify_group(group, {})

    def test_swapped_guest_sources_and_missing_notice(self):
        rust = (ROOT / 'crates/suss-compile/src/portable/macros/record/public.rs').read_text()
        for changed in (rust.replace('public.sus', 'public-macro.sus'), rust.replace('SPDX', '')):
            with self.assertRaises(ValueError):
                provenance.check_guest_source('record/public', changed)

    def test_missing_adaptation_is_rejected(self):
        group = 'sorted-tree-nodes'
        ledger = provenance.read(f'docs/compatibility/{group}/provenance.json')
        del ledger['forms'][0]['patch']
        with patch.object(provenance, 'read', return_value=ledger):
            with self.assertRaisesRegex(ValueError, 'missing patch'):
                provenance.verify_group(group, {})



class RecordAbiProvenance(unittest.TestCase):
    def setUp(self):
        self.data = json.loads(
            (ROOT / 'docs/compatibility/record-macro-foundations/abi-adaptations.json').read_text()
        )

    def test_exact_source_and_instruction_provenance(self):
        self.assertEqual(verify_named_property_abi_adaptation(self.data), 1)

    def test_unrelated_rust_edits_are_allowed(self):
        raw = (ROOT / self.data['source']).read_bytes()
        self.assertEqual(verify_named_property_abi_adaptation(self.data, raw + b'\n'), 1)

    def test_changed_manifest_contract_rejected(self):
        for key, value in {
            'upstream': '0' * 40,
            'allowed-ascii': self.data['allowed-ascii'] + '@',
            'algorithm': 'range-loop',
            'guard-sha256': '0' * 64,
            'guard-location': 'decoy',
        }.items():
            with self.subTest(key=key):
                changed = copy.deepcopy(self.data)
                changed[key] = value
                with self.assertRaises(ValueError):
                    verify_named_property_abi_adaptation(changed)

    def test_mutated_guard_rejected_after_refreshing_file_hash(self):
        source = (ROOT / self.data['source']).read_bytes()
        mutations = {
            'non_ascii_boundary': (b'I32Const(128),', b'I32Const(256),'),
            'non_ascii_comparison': (
                b'I32Const(128),\n        I32GeU,',
                b'I32Const(128),\n        I32GtU,'),
            'mask_whitelist': (
                b'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_$',
                b'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_$@'),
            'mask_word_selection': (b'I32Const(64),\n        I32LtU,',
                                    b'I32Const(64),\n        I32GtU,'),
            'mask_bit_test': (b'I64And,\n        I64Eqz,', b'I64Or,\n        I64Eqz,'),
            'lowercase_bound': (b'I32Const(25),', b'I32Const(26),'),
            'lowercase_bypass_reserved': (
                b'I32Const(25),\n        I32LeU,\n        If(BlockType::Empty),',
                b'I32Const(25),\n        I32LeU,\n        If(BlockType::Empty), I32Const(1), Return,'),
            'reserved_spelling': (b'        "constructor",\n        "__proto__",',
                                  b'        "constructoz",\n        "__proto__",'),
            'reserved_tail_comparison': (b'I32Eq,\n                        I32And,',
                                         b'I32Ne,\n                        I32And,'),
            'reserved_rejection': (
                b'body.extend([If(BlockType::Empty), I32Const(0), Return, End]);',
                b'body.extend([If(BlockType::Empty), I32Const(1), Return, End]);'),
            'reserved_length_bucket_acceptance': (
                b'body.extend([I32Const(1), Return, End]);',
                b'body.extend([I32Const(0), Return, End]);'),
            'empty_name_acceptance': (
                b'LocalGet(3),\n        I32Eqz,\n        If(BlockType::Empty),\n        I32Const(1),',
                b'LocalGet(3),\n        I32Eqz,\n        If(BlockType::Empty),\n        I32Const(0),'),
        }
        for name, (old, new) in mutations.items():
            with self.subTest(mutation=name):
                self.assertEqual(source.count(old), 1)
                # Leave the original tokens as a decoy outside the guard.
                mutated = source.replace(old, new, 1) + b'\n/* Decoy: ' + old + b' */\n'
                changed = copy.deepcopy(self.data)
                with self.assertRaisesRegex(ValueError, 'complete guard differs'):
                    verify_named_property_abi_adaptation(changed, mutated)

    def test_refreshed_guard_hash_cannot_authorize_new_algorithm(self):
        source = (ROOT / self.data['source']).read_bytes()
        mutated = source.replace(b'I32Const(128),', b'I32Const(256),', 1)
        start = mutated.index(b'    // Named instance access must not mistake')
        end = mutated.index(b'    // Stride one is a field schema')
        changed = copy.deepcopy(self.data)
        changed['guard-sha256'] = hashlib.sha256(mutated[start:end]).hexdigest()
        with self.assertRaisesRegex(ValueError, 'guard identity mismatch'):
            verify_named_property_abi_adaptation(changed, mutated)


class RecordFactoryProvenance(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.provenance = json.loads((ROOT / 'docs/compatibility/record-macro-foundations/factory-adaptations.json').read_text())
        cls.host = re.sub(r',(?=\))', '', re.sub(r'\s+', '', (ROOT / 'crates/suss-compile/src/portable/macros/host.rs').read_text()))

    def test_complete_source_adaptations(self):
        self.assertEqual(verify_factory_adaptations(self.provenance), 2)

    def test_stale_file_source_original_and_declaration_hashes_rejected(self):
        for location, key in [('top', 'source'), ('top', 'compiled-source-sha256'),
                              ('form', 'original-sha256'), ('form', 'adapted-declaration-sha256')]:
            with self.subTest(location=location, key=key):
                data = copy.deepcopy(self.provenance)
                target = data if location == 'top' else data['forms'][0]
                target[key] = '0' * 64
                with self.assertRaises(ValueError):
                    verify_factory_adaptations(data)

    def test_missing_reordered_duplicate_forms_rejected(self):
        for mutation in ['missing', 'reordered', 'duplicate']:
            with self.subTest(mutation=mutation):
                data = copy.deepcopy(self.provenance)
                if mutation == 'missing':
                    data['forms'].pop()
                elif mutation == 'reordered':
                    data['forms'].reverse()
                else:
                    data['forms'][1] = copy.deepcopy(data['forms'][0])
                with self.assertRaises(ValueError):
                    verify_factory_adaptations(data)

    def test_stale_missing_reordered_duplicate_helper_declarations_rejected(self):
        for mutation in ['stale', 'missing', 'reordered', 'duplicate']:
            with self.subTest(mutation=mutation):
                data = copy.deepcopy(self.provenance)
                helpers = data['helper-declarations']
                if mutation == 'stale':
                    helpers[0]['sha256'] = '0' * 64
                elif mutation == 'missing':
                    helpers.pop()
                elif mutation == 'reordered':
                    helpers.reverse()
                else:
                    helpers[1] = copy.deepcopy(helpers[0])
                with self.assertRaises(ValueError):
                    verify_factory_adaptations(data)

    def test_bootstrap_installation_and_artifact_dependency_required(self):
        for old in ['macros.session.eval_privileged(crate::portable_record_factories::SOURCE)?;',
                    'dependencies.push(("record-factory-source".into(), crate::portable::bootstrap::sha256(crate::portable_record_factories::SOURCE.as_bytes())));']:
            with self.subTest(old=old):
                old = re.sub(r'\s+', '', old)
                self.assertIn(old, self.host)
                with self.assertRaises(ValueError):
                    verify_factory_adaptations(self.provenance, self.host.replace(old, ''))


class RecordLabelProvenance(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.provenance = json.loads((ROOT / 'docs/compatibility/record-macro-foundations/label-adaptations.json').read_text())
        cls.host = re.sub(r',(?=\))', '', re.sub(r'\s+', '', (ROOT / 'crates/suss-compile/src/portable/macros/host.rs').read_text()))

    def test_complete_retained_inputs_and_source_identities(self):
        self.assertEqual(verify_label_adaptations(self.provenance), 4)

    def test_stale_hashes_missing_and_reordered_inputs_rejected(self):
        for mutation in ['file', 'source', 'original', 'missing', 'reordered']:
            with self.subTest(mutation=mutation):
                data = copy.deepcopy(self.provenance)
                if mutation == 'file':
                    data['source'] = 'wrong.sus'
                elif mutation == 'source':
                    data['compiled-source-sha256'] = '0' * 64
                elif mutation == 'original':
                    data['originals'][0]['sha256'] = '0' * 64
                elif mutation == 'missing':
                    data['originals'].pop()
                else:
                    data['originals'].reverse()
                with self.assertRaises(ValueError):
                    verify_label_adaptations(data)

    def test_changed_declaration_hashes_and_identity_sets_rejected(self):
        for mutation in ['stale', 'missing', 'reordered', 'duplicate', 'missing_namespace']:
            with self.subTest(mutation=mutation):
                data = copy.deepcopy(self.provenance)
                declarations = data['declarations']
                if mutation == 'stale':
                    declarations[0]['sha256'] = '0' * 64
                elif mutation == 'missing':
                    declarations.pop()
                else:
                    if mutation == 'reordered':
                        declarations.reverse()
                    elif mutation == 'duplicate':
                        declarations[2] = copy.deepcopy(declarations[1])
                    else:
                        declarations.pop(0)
                with self.assertRaises(ValueError):
                    verify_label_adaptations(data)

    def test_extra_top_level_expression_rejected_after_refreshing_both_hashes(self):
        source_bytes = (ROOT / self.provenance['source']).read_bytes()
        mutated = source_bytes + b'\n(set! side-effect true)\n'
        data = copy.deepcopy(self.provenance)
        data['compiled-source-sha256'] = hashlib.sha256(mutated).hexdigest()
        with self.assertRaisesRegex(ValueError, 'top-level form count'):
            verify_label_adaptations(data, source_bytes=mutated)

    def test_bootstrap_and_cache_identity_required(self):
        for old in ['macros.session.eval_privileged(crate::portable_record_label::SOURCE)?;',
                    'dependencies.push(("record-label-source".into(), crate::portable::bootstrap::sha256(crate::portable_record_label::SOURCE.as_bytes())));']:
            with self.subTest(old=old):
                old = re.sub(r'\s+', '', old)
                self.assertIn(old, self.host)
                with self.assertRaises(ValueError):
                    verify_label_adaptations(self.provenance, self.host.replace(old, ''))


class PublicRecordProvenance(unittest.TestCase):
    def setUp(self):
        self.data = json.loads((ROOT / 'docs/compatibility/record-macro-foundations/public-adaptations.json').read_text())

    def test_complete_integrated_sources(self):
        self.assertEqual(verify_public_adaptations(self.data), 4)

    def test_stale_sources_constants_and_inputs_rejected(self):
        for kind in ['source', 'constant', 'input']:
            with self.subTest(kind=kind):
                data = copy.deepcopy(self.data)
                if kind == 'source': data['sources'][0]['sha256'] = '0' * 64
                elif kind == 'constant': data['sources'][0]['path'] = 'wrong.sus'
                else: data['retained-inputs'][0]['sha256'] = '0' * 64
                with self.assertRaises(ValueError): verify_public_adaptations(data)

    def test_missing_reordered_and_duplicate_identities_rejected(self):
        for key in ['sources', 'retained-inputs']:
            for kind in ['missing', 'reordered', 'duplicate']:
                with self.subTest(key=key, kind=kind):
                    data = copy.deepcopy(self.data)
                    if kind == 'missing': data[key].pop()
                    elif kind == 'reordered': data[key].reverse()
                    else: data[key][1] = copy.deepcopy(data[key][0])
                    with self.assertRaises(ValueError): verify_public_adaptations(data)


class WhenLetProvenance(unittest.TestCase):
    def test_no_development_hashes(self):
        record = provenance.read('docs/compatibility/when-let/provenance.json')
        self.assertFalse(any(k.startswith(('crates/', 'scripts/')) for k in record['files']))
        self.assertNotIn('extraction_tool_sha256', record)

    def test_change_to_guest_source_is_detected(self):
        real = Path.read_text
        def changed(path, *args, **kwargs):
            source = real(path, *args, **kwargs)
            if path.name == 'when-let-cases.json':
                return source.replace('(do ', '(do nil ')
            return source
        with patch.object(Path, 'read_text', changed):
            with self.assertRaisesRegex(ValueError, 'changed when-let guest source'):
                provenance.verify_when_let()


class SequenceProvenance(unittest.TestCase):
    def test_printer_expansion_rejects_rewritten_reordered_and_invented_stanzas(self):
        statement = next(s for s in self.record['statements']
                         if s.get('patch') == 'docs/compatibility/patches/printing-collection-extensions.json')
        original = provenance.json_data(
            provenance.repository_file(provenance.ROOT, statement['patch']).read_bytes())
        forms = provenance.Scanner(original['replacement']).all()[0].children[1:]
        first, second = [original['replacement'][f.start:f.end] for f in forms[:2]]
        for replacement in [
            original['replacement'].replace('LazySeq', 'InventedSeq', 1),
            original['replacement'].replace('opts coll)', 'opts nil)', 1),
            '(do ' + second + first + ')',
            '(do ' + first + first + ')',
            '(do)',
        ]:
            changed = copy.deepcopy(original)
            changed['replacement'] = replacement
            decode = provenance.json_data
            def changed_patch(raw):
                value = decode(raw)
                return changed if value == original else value
            with patch.object(provenance, 'json_data', side_effect=changed_patch):
                with self.assertRaisesRegex(ValueError, 'ordered exact source stanzas'):
                    provenance.verify_payload(self.record, self.source, self.loader)

    def test_full_comparable_rejects_missing_reordered_changed_and_duplicate_targets(self):
        statement = next(s for s in self.record['statements']
                         if s.get('patch') == 'docs/compatibility/patches/sorted-node-full-IComparable.json')
        original = provenance.json_data(provenance.repository_file(provenance.ROOT, statement['patch']).read_bytes())
        forms = provenance.Scanner(original['replacement']).all()[0].children[1:]
        stanzas = [original['replacement'][f.start:f.end] for f in forms]
        mutations = ['(do ' + ' '.join(stanzas[:i] + stanzas[i + 1:]) + ')' for i in range(7)]
        mutations += ['(do ' + ' '.join(reversed(stanzas)) + ')',
                      '(do ' + ' '.join(stanzas + [stanzas[-1]]) + ')',
                      original['replacement'].replace('compare-indexed x y', 'compare-indexed y x', 1),
                      original['replacement'].replace('" to "', '" against "', 1),
                      original['replacement'].replace('RedNode', 'InventedNode', 1)]
        decode = provenance.json_data
        for replacement in mutations:
            changed = copy.deepcopy(original); changed['replacement'] = replacement
            def changed_patch(raw):
                value = decode(raw)
                return changed if value == original else value
            with patch.object(provenance, 'json_data', side_effect=changed_patch):
                with self.assertRaisesRegex(ValueError, 'all seven ordered complete adapted stanzas'):
                    provenance.verify_payload(self.record, self.source, self.loader)

    def setUp(self):
        self.record = provenance.json_data((provenance.ROOT / provenance.PROVENANCE).read_bytes())
        self.source = (provenance.ROOT / 'clojurescript/src/main/cljs/cljs/core.cljs').read_text()
        self.loader = (provenance.ROOT / self.record['loader']).read_text()

    def test_complete_source_forms_and_notice_match(self):
        provenance.verify_payload(self.record, self.source, self.loader)

    def test_changed_bounds_hash_body_and_extra_setup_are_rejected(self):
        for field, value in [('line', self.record['statements'][0]['line'] + 1),
                             ('sha256', '0' * 64)]:
            record = copy.deepcopy(self.record)
            record['statements'][0][field] = value
            with self.assertRaisesRegex(ValueError, 'complete matching source form'):
                provenance.verify_payload(record, self.source, self.loader)
        for loader in [self.loader.replace('(EmptyList. nil)', '(EmptyList. false)'),
                       self.loader + '\n(def unreviewed 7)\n']:
            with self.assertRaisesRegex(ValueError, 'differs from retained'):
                provenance.verify_payload(self.record, self.source, loader)

    def test_missing_license_notice_is_rejected(self):
        with self.assertRaisesRegex(ValueError, 'complete upstream notice'):
            provenance.verify_payload(self.record, self.source, self.loader[self.loader.index('(set!'):])

    def test_standalone_patch_rejects_stale_hash_target_and_extra_forms(self):
        statement = next(s for s in self.record['statements'] if 'patch' in s)
        original = provenance.json_data(
            provenance.repository_file(provenance.ROOT, statement['patch']).read_bytes())
        for field, value in [
            ('source-sha256', '0' * 64),
            ('replacement', '(extend-type number IHash (-hash [o] 0))'),
            ('replacement', original['replacement'] + '\n(def extra 7)'),
            ('rationale', ''),
            ('schema', True),
        ]:
            changed = copy.deepcopy(original)
            changed[field] = value
            with patch.object(provenance, 'json_data', return_value=changed):
                with self.assertRaises(ValueError):
                    provenance.verify_payload(self.record, self.source, self.loader)

        changed_record = copy.deepcopy(self.record)
        next(s for s in changed_record['statements'] if 'patch' in s)['patch-sha256'] = '0' * 64
        with self.assertRaisesRegex(ValueError, 'patch file hash mismatch'):
            provenance.verify_payload(changed_record, self.source, self.loader)

    def test_vector_property_munging_preserves_exact_canonical_target(self):
        statement = next(s for s in self.record['statements']
                         if s.get('patch') == 'docs/compatibility/patches/vector-empty-node.json')
        original = provenance.json_data(
            provenance.repository_file(provenance.ROOT, statement['patch']).read_bytes())
        changed = copy.deepcopy(original)
        changed['replacement'] = changed['replacement'].replace('EMPTY_NODE', 'DIFFERENT_NODE')
        decode = provenance.json_data
        def changed_patch(raw):
            value = decode(raw)
            return changed if value == original else value
        with patch.object(provenance, 'json_data', side_effect=changed_patch):
            with self.assertRaisesRegex(ValueError, 'preserve one complete form and target'):
                provenance.verify_payload(self.record, self.source, self.loader)

    def test_map_threshold_munging_preserves_exact_canonical_target(self):
        statement = next(s for s in self.record['statements']
                         if s.get('patch') == 'docs/compatibility/patches/array-map-threshold.json')
        original = provenance.json_data(
            provenance.repository_file(provenance.ROOT, statement['patch']).read_bytes())
        changed = copy.deepcopy(original)
        changed['replacement'] = changed['replacement'].replace('HASHMAP_THRESHOLD', 'OTHER_THRESHOLD')
        decode = provenance.json_data
        def changed_patch(raw):
            value = decode(raw)
            return changed if value == original else value
        with patch.object(provenance, 'json_data', side_effect=changed_patch):
            with self.assertRaisesRegex(ValueError, 'preserve one complete form and target'):
                provenance.verify_payload(self.record, self.source, self.loader)


class BitwiseProvenanceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.document, cls.source = provenance.check_bitwise()

    def test_current_conditional_source_matches_pin_and_complete_region(self):
        provenance.verify_bitwise(self.document, self.source)

    def test_changed_pin_file_hash_and_region_hash_are_rejected(self):
        for field in ['upstream', 'source-file-sha256']:
            document = deepcopy(self.document)
            document[field] = '0' * 64
            with self.subTest(field=field), self.assertRaises(ValueError):
                provenance.verify_bitwise(document, self.source)
        document = deepcopy(self.document)
        document['conditional-imul']['source-region-sha256'] = '0' * 64
        with self.assertRaisesRegex(ValueError, 'region hash'):
            provenance.verify_bitwise(document, self.source)

    def test_truncated_or_comment_extended_region_fails_even_with_matching_hash(self):
        for start, end in [(953, 955), (953, 966)]:
            document = deepcopy(self.document)
            region = document['conditional-imul']
            region['line'], region['end-line'] = start, end
            region['source-region-sha256'] = provenance.digest(
                b''.join(self.source.splitlines(keepends=True)[start - 1:end]))
            with self.subTest(end=end), self.assertRaises(ValueError):
                provenance.verify_bitwise(document, self.source)

    def test_invalid_ranges_and_duplicate_metadata_fields_are_rejected(self):
        for start, end in [(True, 964), (0, 964), (965, 964), (953, 999999)]:
            document = deepcopy(self.document)
            region = document['conditional-imul']
            region['line'], region['end-line'] = start, end
            with self.subTest(start=start, end=end), self.assertRaisesRegex(ValueError, 'range'):
                provenance.verify_bitwise(document, self.source)
        with self.assertRaisesRegex(ValueError, 'duplicate'):
            provenance.json_data('{"schema":1,"schema":1}')


class RetentionTests(unittest.TestCase):
    def setUp(self):
        self.originals = {identity: {'form': f'(def declaration-{i} {i})'} for i, identity in enumerate(provenance.TRANSDUCER_IDS)}
        self.files = {f'{i}-source.cljs': (self.originals[identity]['form'] + '\n').encode()
                      for i, identity in enumerate(provenance.TRANSDUCER_IDS)}
        self.ledger = {'upstream': provenance.PIN, 'license': 'EPL-1.0', 'forms': [
            {'id': identity, 'retained': f'{i}-source.cljs',
             'sha256': digest(self.originals[identity]['form'].encode()),
             'retained-file-sha256': digest(self.files[f'{i}-source.cljs'])}
            for i, identity in enumerate(provenance.TRANSDUCER_IDS)]}

    def test_complete_retention(self):
        provenance.verify_retention(self.ledger, self.originals, self.files)

    def test_changed_license_is_rejected(self):
        self.ledger['license'] = 'MIT'
        with self.assertRaisesRegex(ValueError, 'license'):
            provenance.verify_retention(self.ledger, self.originals, self.files)

    def test_missing_declaration_is_not_an_empty_success(self):
        self.ledger['forms'].pop()
        with self.assertRaisesRegex(ValueError, 'identities'):
            provenance.verify_retention(self.ledger, self.originals, self.files)

    def test_duplicate_identity_is_rejected(self):
        self.ledger['forms'][1] = copy.deepcopy(self.ledger['forms'][0])
        with self.assertRaisesRegex(ValueError, 'identities'):
            provenance.verify_retention(self.ledger, self.originals, self.files)

    def test_case_collision_is_rejected_before_reading_files(self):
        self.ledger['forms'][3]['retained'] = 'Empty.cljs'
        self.ledger['forms'][4]['retained'] = 'EMPTY.cljs'
        with self.assertRaisesRegex(ValueError, 'collide'):
            provenance.verify_retention(self.ledger, self.originals, self.files)

    def test_changed_source_cannot_be_blessed_by_updating_only_retained_hash(self):
        self.files['0-source.cljs'] = b'(def different 99)\n'
        self.ledger['forms'][0]['retained-file-sha256'] = digest(self.files['0-source.cljs'])
        with self.assertRaisesRegex(ValueError, 'whole original'):
            provenance.verify_retention(self.ledger, self.originals, self.files)

    def test_stale_retained_hash_is_rejected(self):
        self.ledger['forms'][0]['retained-file-sha256'] = '0' * 64
        with self.assertRaisesRegex(ValueError, 'retained file hash'):
            provenance.verify_retention(self.ledger, self.originals, self.files)


class FunctionParameterProvenance(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.provenance = json.loads(((ROOT / 'docs/compatibility/function-parameters') / 'provenance.json').read_text())

    def test_complete_closed_retention(self):
        self.assertEqual(provenance.verify_dependencies(provenance.PARAMETERS, self.provenance), 5)

    def test_missing_reordered_and_duplicate_dependencies_rejected(self):
        for mutation in ('missing', 'reordered', 'duplicate'):
            with self.subTest(mutation=mutation):
                data = copy.deepcopy(self.provenance)
                if mutation == 'missing':
                    data['forms'].pop()
                elif mutation == 'reordered':
                    data['forms'][0], data['forms'][1] = data['forms'][1], data['forms'][0]
                else:
                    data['forms'][1] = copy.deepcopy(data['forms'][0])
                with self.assertRaises(ValueError):
                    provenance.verify_dependencies(provenance.PARAMETERS, data)

    def test_false_hash_range_context_or_execution_claim_rejected(self):
        for key, value in [('sha256', '0' * 64), ('end-line', 1), ('reader-context', [':clj']), ('status', 'executed')]:
            with self.subTest(key=key):
                data = copy.deepcopy(self.provenance)
                data['forms'][0][key] = value
                with self.assertRaises(ValueError):
                    provenance.verify_dependencies(provenance.PARAMETERS, data)


class RecordAnalyzerProvenance(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.provenance = json.loads(((ROOT / 'docs/compatibility/record-analyzer-context') / 'provenance.json').read_text())

    def test_complete_closed_retention(self):
        self.assertEqual(provenance.verify_dependencies(provenance.ANALYZER, self.provenance), 46)

    def test_missing_reordered_and_duplicate_dependencies_rejected(self):
        for mutation in ('missing', 'reordered', 'duplicate'):
            with self.subTest(mutation=mutation):
                data = copy.deepcopy(self.provenance)
                if mutation == 'missing':
                    data['forms'].pop()
                elif mutation == 'reordered':
                    data['forms'][0], data['forms'][1] = data['forms'][1], data['forms'][0]
                else:
                    data['forms'][1] = copy.deepcopy(data['forms'][0])
                with self.assertRaises(ValueError):
                    provenance.verify_dependencies(provenance.ANALYZER, data)

    def test_false_hash_range_context_or_execution_claim_rejected(self):
        for key, value in [('sha256', '0' * 64), ('end-line', 1), ('reader-context', [':cljs']), ('status', 'executed')]:
            with self.subTest(key=key):
                data = copy.deepcopy(self.provenance)
                data['forms'][0][key] = value
                with self.assertRaises(ValueError):
                    provenance.verify_dependencies(provenance.ANALYZER, data)


class RuntimeGraphProvenance(unittest.TestCase):
    def setUp(self):
        self.recipe = json.loads((ROOT / 'docs/compatibility/core-import.json').read_text())
        start = provenance.group_start(provenance.GRAPH_IDS, self.recipe)
        self.patches = {entry['id']:json.loads((ROOT / entry['patch']).read_text()) for entry in self.recipe['forms'][start:start + len(provenance.GRAPH_IDS)]}

    def test_whole_closed_group(self):
        self.assertEqual(provenance.verify_runtime(provenance.GRAPH_IDS, self.recipe,self.patches),10)

    def test_missing_reordered_duplicate_and_wrong_hash_rejected(self):
        for change in ('missing','reordered','duplicate','hash'):
            recipe = copy.deepcopy(self.recipe)
            start = provenance.group_start(provenance.GRAPH_IDS, recipe)
            if change == 'missing': recipe['forms'].pop(start + len(provenance.GRAPH_IDS) - 1)
            elif change == 'reordered': recipe['forms'][start:start + len(provenance.GRAPH_IDS)] = recipe['forms'][start:start + len(provenance.GRAPH_IDS)][::-1]
            elif change == 'duplicate': recipe['forms'].append(copy.deepcopy(recipe['forms'][start]))
            else: recipe['forms'][start]['source-sha256'] = '0'*64
            with self.subTest(change=change),self.assertRaises(ValueError): provenance.verify_runtime(provenance.GRAPH_IDS, recipe,self.patches)

    def test_removed_branch_or_wrong_counter_declaration_rejected(self):
        for identity,replacement in [(provenance.GRAPH_IDS[0],'(def comp identity)'),(provenance.GRAPH_IDS[2],'(def juxt vector)'),(provenance.GRAPH_IDS[8],'(defonce gensym_counter nil)'),(provenance.GRAPH_IDS[9],'(def gensym (fn [] nil))')]:
            patches = copy.deepcopy(self.patches)
            patches[identity]['replacement'] = replacement
            with self.subTest(identity=identity),self.assertRaises(ValueError): provenance.verify_runtime(provenance.GRAPH_IDS, self.recipe,patches)


class ParameterRuntimeProvenance(unittest.TestCase):
    def setUp(self):
        self.recipe = json.loads((ROOT / 'docs/compatibility/core-import.json').read_text())
        start = provenance.group_start(provenance.PARAMETER_IDS, self.recipe)
        self.patches = {entry['id']: json.loads((ROOT / entry['patch']).read_text()) for entry in self.recipe['forms'][start:start + len(provenance.PARAMETER_IDS)]}
    def test_complete_group(self):
        self.assertEqual(provenance.verify_runtime(provenance.PARAMETER_IDS, self.recipe, self.patches), 6)
    def test_missing_reordered_duplicate_and_wrong_hash(self):
        for change in ('missing', 'reorder', 'duplicate', 'hash'):
            data = copy.deepcopy(self.recipe)
            start = provenance.group_start(provenance.PARAMETER_IDS, data)
            if change == 'missing': data['forms'].pop(start + len(provenance.PARAMETER_IDS) - 1)
            elif change == 'reorder': data['forms'][start:start + len(provenance.PARAMETER_IDS)] = data['forms'][start:start + len(provenance.PARAMETER_IDS)][::-1]
            elif change == 'duplicate': data['forms'].append(copy.deepcopy(data['forms'][start]))
            else: data['forms'][start]['source-sha256'] = '0' * 64
            with self.subTest(change=change), self.assertRaises(ValueError): provenance.verify_runtime(provenance.PARAMETER_IDS, data, self.patches)
    def test_omitted_branch_booleanization_or_alias_rejected(self):
        for identity, source in [(provenance.PARAMETER_IDS[0], '(def LITE_MODE true)'), (provenance.PARAMETER_IDS[2], '(def --destructure-map identity)'),
                                 (provenance.PARAMETER_IDS[3], '(def reverse rseq)'), (provenance.PARAMETER_IDS[4], '(def vector vec)'),
                                 (provenance.PARAMETER_IDS[5], '(def some (fn [pred coll] (boolean (pred (first coll)))))')]:
            patches = copy.deepcopy(self.patches)
            patches[identity]['replacement'] = source
            with self.subTest(identity=identity), self.assertRaises(ValueError): provenance.verify_runtime(provenance.PARAMETER_IDS, self.recipe, patches)


if __name__ == '__main__':
    unittest.main()
