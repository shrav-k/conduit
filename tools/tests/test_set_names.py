"""Retired names preserve word boundaries and scopes through checks and rewrites."""

import contextlib
import importlib.util
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

MODULE = Path(__file__).resolve().parents[1] / 'set_names.py'
spec = importlib.util.spec_from_file_location('names', MODULE)
names = importlib.util.module_from_spec(spec)
spec.loader.exec_module(names)
CATALOG = names.NAMES.read_text()


class NamesTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        for name, value in {'ROOT': self.root, 'NAMES': self.root / 'spec/names.yaml',
                            'INTERFACE': self.root / 'spec/interface/implementation.yaml',
                            'EXAMPLES': self.root / 'spec/schemas/examples'}.items():
            changed = patch.object(names, name, value)
            changed.start()
            self.addCleanup(changed.stop)
        self.write('spec/names.yaml', CATALOG)
        self.current, _ = names.read_names()
        self.write('spec/interface/implementation.yaml',
                   '- id: TEST-003\n  title: Name substitution\n  layer: interface\n  level: must\n'
                   '  when: >-\n    A caller provides `token`.\n  then: >-\n    Read '
                   + self.current['metaPrefix'] + 'implementation.\n  observable: >-\n    A reply.')
        self.write('spec/seed.md', '\n'.join(
            f'`{value}`' for value in self.current.values()) + '\n')

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def retire(self, *entries):
        self.write('spec/names.yaml', CATALOG.split('\nretired:', 1)[0]
                   + '\nretired:\n' + ''.join(f'  - {entry}\n' for entry in entries))

    def check(self):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            code = names.check(list(names.DEFAULT_ROOTS))
        return code, output.getvalue()

    def test_default_roots_and_minimal_tree(self):
        self.assertIn('conduitd', names.DEFAULT_ROOTS)
        self.assertNotIn('engine', names.DEFAULT_ROOTS)
        self.assertEqual(self.check()[0], 0)

    def test_retired_name_matches_whole_words_case_sensitively(self):
        self.retire('capability')
        self.write('spec/prose.md', 'capabilities capability_extra xcapability Capability\n')
        self.assertEqual(self.check()[0], 0)
        self.write('spec/prose.md', 'A capability, here.\n')
        code, output = self.check()
        self.assertEqual(code, 1)
        self.assertIn("spec/prose.md:1: retired name 'capability'", output)

    def test_scopes_and_names_containing_spaces(self):
        self.retire('core operation @ spec/ conduitd/', 'old term')
        self.write('packages/example/README.md', 'core operation\n')
        self.assertEqual(self.check()[0], 0)
        self.write('conduitd/README.md', 'core operation\n')
        self.assertIn("conduitd/README.md:1: retired name 'core operation'", self.check()[1])
        self.write('packages/example/README.md', 'old term\n')
        self.assertIn("packages/example/README.md:1: retired name 'old term'", self.check()[1])
        self.write('spec/prose.md', 'old term\n')
        self.assertIn("spec/prose.md:1: retired name 'old term'", self.check()[1])

    def test_write_preserves_scoped_entries(self):
        self.retire('core operation @ spec/ conduitd/', 'old term')
        output = io.StringIO()
        with contextlib.redirect_stdout(output), patch.object(
                names.sys, 'argv', ['set_names.py', '--identity', 'tokenFile=proof', '--write']):
            code = names.main()
        self.assertEqual(code, 0, output.getvalue())
        changed, retired = names.read_names()
        self.assertEqual(changed['tokenFile'], 'proof')
        self.assertIn('`proof`', (self.root / 'spec/READING.md').read_text())
        self.assertEqual(retired, [('core operation', ('spec/', 'conduitd/')), ('old term', ())])
        self.assertIn('  - core operation @ spec/ conduitd/\n', names.NAMES.read_text())

    def test_existing_name_checks_still_fail(self):
        for content, diagnostic in [
            ('apiVersion: example.org/wrong/v0\n', '`apiVersion` is'),
            ('other.example/implementation\n', '`_meta` key'),
            ('CONDUIT_MISSPELLED\n', "variable 'CONDUIT_MISSPELLED'")]:
            with self.subTest(content=content):
                self.write('spec/prose.md', content)
                code, output = self.check()
                self.assertEqual(code, 1)
                self.assertIn(diagnostic, output)

    def test_isolation_variable_is_a_known_variable(self):
        self.assertIn('isolationVariable', names.VARIABLE_KEYS)
        self.assertEqual(self.current['isolationVariable'], 'CONDUIT_ISOLATION')
        self.write('spec/prose.md', 'Every program is given CONDUIT_ISOLATION.\n')
        self.assertEqual(self.check()[0], 0)
        self.write('spec/prose.md', 'Every program is given CONDUIT_MISSPELLED.\n')
        code, output = self.check()
        self.assertEqual(code, 1)
        self.assertIn("variable 'CONDUIT_MISSPELLED'", output)


class PromiseIdTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        changed = patch.object(names, 'ROOT', self.root)
        changed.start()
        self.addCleanup(changed.stop)
        self.git('init', '-q')

    def git(self, *args):
        return subprocess.run(
            ['git', '-c', 'user.name=Conduit work order',
             '-c', 'user.email=work-orders@conduit.invalid', '-c', 'commit.gpgsign=false', *args],
            cwd=self.root, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)

    def write(self, path, text):
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)

    def commit(self):
        self.git('add', '-A')
        self.git('commit', '-qm', 'Synthetic promise definitions')

    def history(self, tag_text, base_text=None, outside=''):
        self.write('spec/promises/rules.yaml', tag_text)
        self.write('draft.md', outside)
        self.commit()
        self.git('tag', 'pre-v0-reset')
        if base_text is not None:
            self.write('spec/promises/rules.yaml', base_text)
            self.commit()
        self.git('update-ref', 'refs/remotes/origin/main', 'HEAD')

    def check(self):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            result = names.check_promise_ids()
        return result, output.getvalue()

    def test_kept_id_passes(self):
        self.history('- id: KEEP-001\n')
        self.assertEqual(self.check()[0], 0)

    def test_id_absent_at_tag_passes(self):
        self.history('- id: KEEP-001\n')
        self.write('spec/promises/new.yaml', '- id: NEW-001\n')
        self.assertEqual(self.check()[0], 0)

    def test_retired_id_defined_again_is_refused(self):
        self.history('- id: OLD-001\n', '- id: KEEP-001\n')
        self.write('spec/promises/rules.yaml', '- id: OLD-001\n')
        result, output = self.check()
        self.assertEqual(result, 1)
        self.assertIn('spec/promises/rules.yaml:1: OLD-001:', output)
        self.assertIn('retired IDs cannot be reused', output)

    def test_id_only_outside_spec_at_tag_is_refused(self):
        self.history('- id: KEEP-001\n', outside='Draft: CON-032\n')
        self.write('spec/promises/new.yaml', '- id: CON-032\n')
        result, output = self.check()
        self.assertEqual(result, 1)
        self.assertIn('spec/promises/new.yaml:1: CON-032:', output)

    def test_duplicate_definition_is_refused(self):
        self.history('- id: KEEP-001\n')
        self.write('spec/promises/rules.yaml', '- id: KEEP-001\n- id: KEEP-001\n')
        result, output = self.check()
        self.assertEqual(result, 1)
        self.assertIn('spec/promises/rules.yaml:2: KEEP-001: defined twice', output)

    def test_new_tpl_1nn_after_block_exists_is_refused(self):
        self.history('- id: KEEP-001\n', '- id: KEEP-001\n- id: TPL-101\n')
        self.write('spec/promises/new.yaml', '- id: TPL-102\n')
        result, output = self.check()
        self.assertEqual(result, 1)
        self.assertIn('spec/promises/new.yaml:1: TPL-102: TPL-1NN is reserved', output)

    def test_missing_tag_fails_and_names_it(self):
        self.write('spec/promises/rules.yaml', '- id: KEEP-001\n')
        self.commit()
        result, output = self.check()
        self.assertEqual(result, 1)
        self.assertEqual(output, 'Promise IDs: cannot read tag pre-v0-reset\n')


class TrackingFixture(unittest.TestCase):
    git = PromiseIdTests.git
    write = PromiseIdTests.write
    commit = PromiseIdTests.commit

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        changed = patch.object(names, 'ROOT', self.root)
        changed.start()
        self.addCleanup(changed.stop)
        self.git('init', '-q')
        self.write('spec/promises/rules.yaml', self.promise('TEST-001') + self.promise('TEST-002'))
        self.write(names.DECISION_CHECKS, 'const DELETED_DECISION_PROMISES: &[&str] = &[];\n')
        self.write('PLAN.md', '## 2. The orders\n\n| ID | State |\n| --- | --- |\n'
                   + ''.join(f'| {key} | not started |\n'
                             for key in ['V-12', 'V-11', 'V-11s-a', 'V-39', 'Network'])
                   + '\n## 3. More\n')
        self.document('conformance/manifest.yaml', {'newPromisesOwed': 'allowed'})
        self.document('conformance/language/index.yaml', {'cases': [
            {'id': 'example', 'case': 'language/example/case.yaml', 'promises': ['TEST-001']}]})
        self.write('conformance/language/example/case.yaml', '{}\n')
        self.owe('TEST-002')
        self.commit()
        self.git('tag', 'pre-v0-reset')
        self.base()

    def base(self):
        self.git('update-ref', 'refs/remotes/origin/main', 'HEAD')

    @staticmethod
    def promise(key, then='It works.', observable='A result is visible.', scalar='>-'):
        return (f'- id: {key}\n  when: >-\n    A caller asks.\n  then: >-\n    {then}\n'
                f'  observable: {scalar}\n    {observable}\n\n')

    def document(self, path, value):
        self.write(path, json.dumps(value, indent=2) + '\n')

    def owe(self, key, kind='uncased', order='v-39'):
        self.document(f'conformance/owed/{order}.yaml', {'promises': [
            {'id': key, 'kind': kind, 'reason': 'A case is owed.'}]})

    def expected(self, reason='The case is not passing yet.'):
        self.document('conformance/expected-failures/v-12.yaml', {'cases': [
            {'id': 'example', 'reason': reason}]})

    def read_change(self):
        return names.PromiseChange()

    def run_check(self, checker):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            result = checker(self.read_change())
        return result, output.getvalue()

    def assert_passes(self, checker):
        result, output = self.run_check(checker)
        self.assertEqual(result, 0, output)
        self.assertIn('Errors: 0', output)

    def assert_refuses(self, checker, diagnostic):
        result, output = self.run_check(checker)
        self.assertEqual(result, 1, output)
        self.assertIn(diagnostic, output)
        return output

    def rewrite(self, key='TEST-001', **kwargs):
        text = self.promise('TEST-001', **kwargs) if key == 'TEST-001' else self.promise('TEST-001')
        text += self.promise('TEST-002', **kwargs) if key == 'TEST-002' else self.promise('TEST-002')
        self.write('spec/promises/rules.yaml', text)


class PromiseViewTests(TrackingFixture):
    source = 'spec/promises/rules.yaml'

    def setUp(self):
        super().setUp()
        self.first = self.record('TEST-001', 'Never expose a hidden name', 'must not')
        self.second = self.record('TEST-002', 'Show the deciding rule', 'must')
        self.write(self.source, self.first + self.second)

    @staticmethod
    def record(key, title, level):
        return (f'- id: {key}\n  title: {title}\n  layer: convention\n  level: {level}\n'
                '  when: >-\n    A caller asks about `<name>`.\n  then: >-\n    Use <kind>.\n'
                '  observable: |-\n    | ID | Cause |\n    | --- | --- |\n'
                '    | TEST-001 | `a|b`  <literal> |\n\n')

    def views(self, write=False, failure=None):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            result = names.promise_views(write)
        self.assertEqual(result, int(failure is not None), output.getvalue())
        if failure:
            self.assertIn(failure, output.getvalue())

    def test_views_are_exact_and_read_only_until_regenerated(self):
        self.views(failure=names.GENERATOR)
        paths = [self.root / path for path in names.VIEWS]
        self.assertFalse(any(p.exists() for p in paths))
        self.views(write=True)
        originals = [p.read_bytes() for p in paths]
        self.views(write=True)
        self.assertEqual(originals, [p.read_bytes() for p in paths])
        for path in paths:
            self.assertIn(names.GENERATOR, path.read_text())
            self.assertNotRegex(path.read_text(), names.PROMISE_DEFINITION)
            path.write_bytes(b'corrupt')
            self.views(failure=path.name)
            self.assertEqual(path.read_bytes(), b'corrupt')
            self.views(write=True)
        index, reading, machine = (p.read_text() for p in paths)
        self.assertIn('[TEST-001](READING.md#test-001)', index)
        self.assertIn('### TEST-001', reading)
        self.assertIn('[Source](promises/rules.yaml#L1)', reading)
        self.assertIn('`<name>`', reading)
        self.assertIn(r'Use \<kind\>', reading)
        self.assertIn('| --- | --- |\n| TEST-001 | `a|b`  <literal> |\n', reading)
        self.assertEqual(json.loads(machine)['promises'][0], {
            'id': 'TEST-001', 'family': 'TEST', 'file': self.source,
            'title': 'Never expose a hidden name', 'layer': 'convention', 'level': 'must not'})
        self.views()

    def test_index_identifies_missing_duplicate_and_misplaced_ids(self):
        self.views(write=True)
        path = self.root / 'spec/index.json'
        parsed = json.loads(path.read_bytes())
        first = parsed['promises'][0]
        first['file'] = 'spec/promises/old.yaml'
        parsed['promises'] = [first, first]
        path.write_text(json.dumps(parsed))
        self.views(failure='duplicate ID TEST-001')
        self.views(failure='TEST-001: index spec/promises/old.yaml')
        self.views(failure='TEST-002: index None')

    def test_layout_and_reader_agreement_including_uncased_ids(self):
        self.views(write=True)
        moved = self.root / 'spec/promises/moved.yaml'
        (self.root / self.source).rename(moved)
        self.views(failure='stale')
        self.views(write=True)
        self.assertIn('spec/promises/moved.yaml', (self.root / 'spec/index.json').read_text())
        outside = self.root / 'spec/misplaced.yaml'
        moved.rename(outside)
        self.views(write=True, failure='definition scan spec/misplaced.yaml')
        outside.rename(moved)
        self.write('spec/promises/nested/misplaced.yaml', self.record('TEST-003', 'Outside', 'must'))
        self.views(write=True, failure='TEST-003')
        (self.root / 'spec/promises/nested/misplaced.yaml').unlink()
        self.write('spec/other.md', self.first)
        self.views(failure='defined twice')
        self.write('spec/other.md', '')
        moved.write_text(self.first)
        self.views(failure='stale')
        self.assert_refuses(names.check_retired_promises, 'TEST-002')
        moved.unlink()
        self.views(write=True, failure='no promises')

    def test_promise_shape_title_polarity_and_uniqueness(self):
        for original, replacement, refusal in [
            ('Never', 'Nevertheless', 'no or never'),
            ('Never', 'Nobody', 'no or never'),
            ('hidden name', 'hidden name.', 'final period'),
            ('Never', 'Never ' + 'word ' * 10, '12 words'),
            ('Never expose a hidden name', '   ', 'nonblank string'),
            ('Never expose a hidden name', 'true', 'nonblank string'),
            ('Never expose', 'Never\n    expose', 'one line'),
            ('  title:', '  extra: key\n  title:', 'in order'),
            ('  title:', '  title: No\n  title:', 'in order'),
            ('  title: Never expose a hidden name\n', '', 'in order'),
            ('  layer: convention\n  level: must not', '  level: must not\n  layer: convention', 'in order'),
            ('convention', 'other', 'choose language'),
            ('must not', 'sometimes', 'choose must'),
            ('TEST-001\n', 'TEST-001 # comment\n', 'bare'),
            ('when: >-', 'when: |-', 'literal tables'),
            ('    A caller', '   A caller', 'four spaces'),
            ('Use <kind>.', 'x' * 93, '97 characters'),
        ]:
            with self.subTest(replacement=replacement):
                self.write(self.source, self.first.replace(original, replacement, 1) + self.second)
                self.views(write=True, failure=refusal)
        self.write(self.source, self.first + self.record('TEST-002', 'NEVER   expose a hidden NAME', 'must'))
        self.views(write=True, failure='duplicate title')
        self.write(self.source, self.first + self.first)
        self.views(write=True, failure='defined twice')


class ChangeReadingTests(TrackingFixture):
    def test_binary_file_without_ids_adds_no_citations(self):
        (self.root / 'spec/archive.tar.gz').write_bytes(b'\x1f\x8b\x08\x00payload\n')
        for state in ['untracked', 'staged', 'committed']:
            with self.subTest(state=state):
                if state == 'staged':
                    self.git('add', 'spec/archive.tar.gz')
                elif state == 'committed':
                    self.commit()
                result, output = self.run_check(names.check_added_citations)
                self.assertEqual(result, 0, output)
                self.assertIn('Promise citations:', output)

    def test_invalid_bytes_do_not_hide_added_citations(self):
        self.write('spec/note.md', 'Old words.\n')
        self.commit()
        self.base()
        for line in [b'\xffTEST-999\n', b'Caf\xe9 cites TEST-999.\n']:
            with self.subTest(line=line):
                (self.root / 'spec/note.md').write_bytes(b'Old words.\n' + line)
                self.assert_refuses(names.check_added_citations,
                                    'spec/note.md:2: TEST-999: cited and not defined')

    def test_non_lf_separators_do_not_hide_added_citations(self):
        self.write('spec/note.md', 'Old words.\n')
        self.commit()
        self.base()
        for separator in '\r\v\f\x1c\x1d\x1e\x85\u2028\u2029':
            with self.subTest(separator=separator):
                self.write('spec/note.md', f'Old words.\nSee{separator}TEST-999 and{separator}TEST-998\n')
                output = self.assert_refuses(names.check_added_citations,
                                            'spec/note.md:2: TEST-999: cited and not defined')
                self.assertIn('spec/note.md:2: TEST-998: cited and not defined', output)

    def test_binary_fake_hunk_does_not_crash(self):
        (self.root / 'conformance/archive.tar.gz').write_bytes(b'\x1f\x8b\xff\r@@ \n')
        self.git('add', 'conformance/archive.tar.gz')
        self.assert_passes(names.check_added_citations)

    def test_binary_fake_hunk_does_not_hide_next_file(self):
        self.write('spec/note.md', 'Old words.\n')
        self.commit()
        self.base()
        (self.root / 'assets').mkdir()
        (self.root / 'assets/blob.bin').write_bytes(b'\x1f\x8b\xff\r@@ -1 +1,9 @@\n')
        self.write('spec/note.md', 'Old words.\nTEST-999\n')
        self.git('add', '-A')
        self.assert_refuses(names.check_added_citations,
                            'spec/note.md:2: TEST-999: cited and not defined')

    def test_removed_binary_fragment_is_not_an_added_citation(self):
        path = self.root / 'conformance/archive.bin'
        path.write_bytes(b'\x1f\x8b\xff\r+TEST-999\n')
        self.commit()
        self.base()
        path.write_bytes(b'\x1f\x8b\xfe\n')
        self.assert_passes(names.check_added_citations)

    def test_invalid_byte_line_keeps_next_line_number(self):
        self.write('spec/note.md', 'Old words.\n')
        self.commit()
        self.base()
        (self.root / 'spec/note.md').write_bytes(b'Old words.\n\xff\nTEST-999\n')
        self.assert_refuses(names.check_added_citations,
                            'spec/note.md:3: TEST-999: cited and not defined')

    def test_untracked_bytes_and_separators_keep_citations_and_line_numbers(self):
        for text, line in [(b'\xffTEST-999\n', 1),
                           (b'\xff\nTEST-999\n', 2),
                           ('First\u2028line\nTEST-999\n'.encode('utf-8'), 2)]:
            with self.subTest(text=text):
                (self.root / 'spec/new.md').write_bytes(text)
                self.assert_refuses(names.check_added_citations,
                                    f'spec/new.md:{line}: TEST-999: cited and not defined')

    def test_definition_comment_with_colons_keeps_location(self):
        path = self.root / 'spec/promises/rules.yaml'
        path.write_text(path.read_text().replace('- id: TEST-001', '- id: TEST-001 # at 10:30:00'))
        self.commit()
        self.base()
        change = self.read_change()
        self.assertEqual(change.before.defined['TEST-001'], ('spec/promises/rules.yaml', 1))
        self.assert_passes(names.check_promise_rewrites)

    def test_binary_attribute_cannot_hide_added_citation(self):
        self.write('spec/note.md', 'Old words.\n')
        self.commit()
        self.base()
        self.write('.gitattributes', 'spec/note.md -diff\n')
        self.write('spec/note.md', 'Old words.\nTEST-999\n')
        self.assert_refuses(names.check_added_citations, 'spec/note.md:2: TEST-999: cited and not defined')

    def test_textconv_cannot_hide_added_citation(self):
        self.write('spec/note.md', 'Old words.\n')
        self.write('.gitattributes', 'spec/note.md diff=hidden\n')
        self.git('config', 'diff.hidden.textconv', 'true')
        self.commit()
        self.base()
        self.write('spec/note.md', 'Old words.\nTEST-999\n')
        self.assert_refuses(names.check_added_citations, 'TEST-999: cited and not defined')

    def test_json_refusals_cite_the_document_rules(self):
        for path, value, rule in [
                ('conformance/owed/v-39.yaml', 'bad JSON', names.REGISTER_RULE),
                ('conformance/expected-failures/v-12.yaml', 'bad JSON',
                 'conformance/README.md#expected-failures'),
                ('conformance/expected-failures/v-12.yaml', '{"cases": {}}',
                 'conformance/README.md#expected-failures'),
                ('conformance/language/index.yaml', 'bad JSON', 'conformance/README.md'),
                ('conformance/language/index.yaml', '{"cases": {}}', 'conformance/README.md'),
                ('conformance/language/index.yaml', '{"cases": [{}]}', 'conformance/README.md')]:
            with self.subTest(path=path, value=value):
                target = self.root / path
                saved = target.read_text() if target.exists() else None
                self.write(path, value)
                with self.assertRaises(ValueError) as caught:
                    self.read_change()
                self.assertIn(rule, str(caught.exception))
                if saved is None:
                    target.unlink()
                else:
                    target.write_text(saved)

    def test_shallow_clone_refused(self):
        target = self.root / 'shallow'
        self.git('clone', '-q', '--depth=1', self.root.as_uri(), str(target))
        with patch.object(names, 'ROOT', target), self.assertRaisesRegex(ValueError, 'clone is shallow'):
            names.PromiseChange()

    def test_untracked_lines_count(self):
        self.write('spec/new.md', 'TEST-999\n')
        self.assertIn(('spec/new.md', 1, 'TEST-999'), self.read_change().added)

    def test_identical_unstaged_move_adds_no_lines(self):
        self.write('spec/old.md', 'TEST-999\n' + 'Old words.\n' * 20)
        self.commit()
        self.base()
        (self.root / 'spec/old.md').rename(self.root / 'spec/new.md')
        self.assertEqual(self.read_change().added, [])
        self.assert_refuses(names.check_added_citations, 'TEST-999: cited and not defined')

    def test_edited_move_counts_in_full_until_staged(self):
        self.write('spec/old.md', 'TEST-999\n' + 'Old words.\n' * 20)
        self.commit()
        self.base()
        (self.root / 'spec/old.md').rename(self.root / 'spec/new.md')
        with (self.root / 'spec/new.md').open('a') as file:
            file.write('New words.\n')
        self.assertEqual(len(self.read_change().added), 22)
        self.assert_refuses(names.check_added_citations, 'TEST-999: cited and not defined')
        self.git('add', '-A')
        self.assertEqual(self.read_change().added, [('spec/new.md', 22, 'New words.')])
        self.assert_refuses(names.check_added_citations, 'TEST-999: cited and not defined')

    def test_invalid_json_names_the_fragment(self):
        self.write('conformance/owed/v-39.yaml', 'not JSON\n')
        with self.assertRaisesRegex(ValueError, 'conformance/owed/v-39.yaml: cannot read JSON'):
            self.read_change()

    def test_fixed_git_text_and_filename_with_spaces(self):
        self.git('config', 'color.ui', 'always')
        self.git('config', 'diff.noprefix', 'true')
        self.write('spec/a file.md', 'old\n')
        self.commit()
        self.base()
        self.write('spec/a file.md', 'TEST-999\n')
        self.assertIn(('spec/a file.md', 1, 'TEST-999'), self.read_change().added)

    def test_added_text_that_looks_like_diff_header(self):
        self.write('spec/note.md', 'Old text.\n')
        self.commit()
        self.base()
        self.write('spec/note.md', '++ b/TEST-999\n')
        self.assertIn(('spec/note.md', 1, '++ b/TEST-999'), self.read_change().added)
        self.assert_refuses(names.check_added_citations, 'spec/note.md:1: TEST-999: cited')


class RetiredPromiseTests(TrackingFixture):
    def test_binary_history_definition_retires_a_promise(self):
        path = self.root / 'spec/archive.tar.gz'
        path.write_bytes(b'\x1f\x8b\x08\x00\n- id: TEST-003 # \xff\n')
        self.commit()
        path.unlink()
        self.commit()
        self.base()
        self.write('spec/promises/later.yaml', self.promise('TEST-003'))
        self.assert_refuses(names.check_retired_promises, 'TEST-003: defined on main since pre-v0-reset')

    def test_history_only_lf_starts_added_definition_lines(self):
        path = self.root / 'spec/archive.tar.gz'
        path.write_bytes(b'\x1f\x8b\x08\x00\r+- id: TEST-003\n')
        self.commit()
        path.unlink()
        self.commit()
        self.base()
        self.write('spec/promises/later.yaml', self.promise('TEST-003'))
        self.assert_passes(names.check_retired_promises)

    def test_binary_attribute_cannot_hide_retirement_history(self):
        self.write('.gitattributes', 'spec/promises/later.yaml -diff\n')
        self.born_after_tag()
        (self.root / 'spec/promises/later.yaml').unlink()
        self.commit()
        self.base()
        self.write('spec/promises/later.yaml', self.promise('TEST-003'))
        self.assert_refuses(names.check_retired_promises, 'TEST-003: defined on main since pre-v0-reset')

    def born_after_tag(self):
        self.write('spec/promises/later.yaml', self.promise('TEST-003'))
        self.commit()
        self.base()

    def test_gaps_stay_closed_and_new_ids_follow_the_last_number(self):
        path = 'spec/promises/more.yaml'
        self.write(path, self.promise('TEST-004') + self.promise('TPL-111'))
        self.commit()
        self.base()
        for key in ['TEST-003', 'TEST-006']:
            self.write(path, (self.promise('TEST-004') + self.promise('TPL-111')
                              + self.promise(key)))
            self.assert_refuses(names.check_retired_promises, 'take TEST-005')
        self.write(path, self.promise('TEST-004') + self.promise('TPL-111')
                   + self.promise('TPL-001') + self.promise('TEST-006') + self.promise('TEST-005'))
        self.assert_passes(names.check_retired_promises)

    def test_citation_to_a_family_born_and_retired_since_the_tag(self):
        path = 'spec/promises/short.yaml'
        self.write(path, self.promise('SHORT-001'))
        self.commit()
        (self.root / path).unlink()
        self.commit()
        self.base()
        self.write('spec/other.md', 'See SHORT-001.')
        self.assert_refuses(names.check_added_citations, 'SHORT-001: cited and not defined')

    def test_retired_since_tag_refused(self):
        self.born_after_tag()
        (self.root / 'spec/promises/later.yaml').unlink()
        self.commit()
        self.base()
        self.write('spec/promises/later.yaml', self.promise('TEST-003'))
        self.assert_refuses(names.check_retired_promises, 'TEST-003: defined on main since pre-v0-reset')

    def test_born_after_tag_kept_or_moved_passes(self):
        self.born_after_tag()
        self.assert_passes(names.check_retired_promises)
        (self.root / 'spec/promises/later.yaml').rename(self.root / 'spec/promises/moved.yaml')
        self.assert_passes(names.check_retired_promises)

    def test_tag_retirement_not_reported_twice(self):
        self.write('spec/promises/rules.yaml', self.promise('TEST-002'))
        self.commit()
        self.base()
        self.rewrite()
        self.assert_passes(names.check_retired_promises)
        self.assert_refuses(lambda _: names.check_promise_ids(), 'retired IDs cannot be reused')

    def test_removed_promise_needs_added_removal_line(self):
        self.write('spec/changes/V-12-old.md', '- Removed: TEST-002; nothing replaces it (D-50).\n')
        self.commit()
        self.base()
        self.write('spec/promises/rules.yaml', self.promise('TEST-001'))
        (self.root / 'conformance/owed/v-39.yaml').unlink()
        self.assert_refuses(names.check_retired_promises, 'TEST-002: defined at the merge base and deleted')
        self.write('spec/changes/V-12-new.md', '- Changed: TEST-002 was removed (D-50).\n')
        self.assert_refuses(names.check_retired_promises, 'no `- Removed:` line')
        self.write('spec/changes/V-12-new.md', '- Removed: TEST-002; nothing replaces it (D-50).\n')
        self.assert_passes(names.check_retired_promises)

    def test_deletion_with_case_and_row_still_needs_note(self):
        self.write('spec/promises/rules.yaml', self.promise('TEST-002'))
        self.document('conformance/language/index.yaml', {'cases': []})
        self.assert_refuses(names.check_retired_promises, 'TEST-001: defined at the merge base and deleted')
        self.write('conduitd/changes/V-12-remove.md', '- Removed: TEST-001 → TEST-002 (D-50).\n')
        self.assert_passes(names.check_retired_promises)


class AddedCitationTests(TrackingFixture):
    def test_constant_comments_and_whitespace_keep_the_list_checked(self):
        for initializer in ['& /* comment */ ["TEST-009"]', '&\n["TEST-009"]']:
            with self.subTest(initializer=initializer):
                self.write(names.DECISION_CHECKS,
                           'const DELETED_DECISION_PROMISES: &[&str] = ' + initializer + ';\n')
                output = self.assert_refuses(names.check_added_citations, 'TEST-009: no code cites it any more')
                self.assertNotIn('runner list is gone', output)

    def test_unreadable_constant_initializer_refused(self):
        for initializer in ['{ &["TEST-009"] }', '&[UNKNOWN]', '&["TEST-009", UNKNOWN]']:
            with self.subTest(initializer=initializer):
                self.write(names.DECISION_CHECKS,
                           'const DELETED_DECISION_PROMISES: &[&str] = ' + initializer + ';\n')
                output = self.assert_refuses(names.check_added_citations,
                                            'DELETED_DECISION_PROMISES: its initializer cannot be read')
                self.assertIn(names.REGISTER_RULE, output)
                self.assertIn('write an array reference', output)
                self.assertNotIn('runner list is gone', output)

    def test_constant_comment_with_cited_literal_passes(self):
        self.listed()
        self.write(names.DECISION_CHECKS,
                   'const DELETED_DECISION_PROMISES: &[&str] = & /* note */ [r#"TEST-009"#];\n')
        self.assert_passes(names.check_added_citations)

    def listed(self):
        self.write(names.DECISION_CHECKS,
                   'const DELETED_DECISION_PROMISES: &[&str] = &["TEST-009"];\n')
        self.write('conduitd/crates/controller/src/rules.rs', 'let rule = "TEST-009";\n')

    def test_undefined_family_citation_refused(self):
        self.write('spec/new.md', 'TEST-999\n')
        self.assert_refuses(names.check_added_citations, 'spec/new.md:1: TEST-999: cited and not defined')

    def test_unchanged_undefined_citations_outside_code_fail(self):
        for folder in ('spec', 'conformance', 'conduitd'):
            self.write(f'{folder}/old.md', 'TEST-999\n')
        self.commit()
        self.base()
        output = self.assert_refuses(names.check_added_citations, 'spec/old.md:1: TEST-999')
        self.assertIn('conformance/old.md:1: TEST-999', output)
        self.assertNotIn('conduitd/old.md', output)

    def test_changelog_and_unknown_family_pass(self):
        self.write('spec/changes/V-12-x.md', '- Removed: TEST-999 (D-50).\n')
        self.write('spec/new.md', 'UNKNOWN-999 SHA-256 xTEST-999 TEST-999_extra\n')
        self.assert_passes(names.check_added_citations)

    def test_conformance_changes_folder_is_not_changelog(self):
        self.write('conformance/changes/V-12-x.md', 'TEST-999\n')
        self.assert_refuses(names.check_added_citations, 'TEST-999: cited and not defined')

    def test_listed_id_in_conduitd_passes(self):
        self.listed()
        self.assert_passes(names.check_added_citations)

    def test_listed_id_in_spec_or_conformance_refused(self):
        self.listed()
        for folder in ['spec', 'conformance']:
            with self.subTest(folder=folder):
                self.write(f'{folder}/new.md', 'TEST-009\n')
                self.assert_refuses(names.check_added_citations, f'{folder}/new.md:1: TEST-009: cited')

    def test_uncited_entry_refused(self):
        self.listed()
        (self.root / 'conduitd/crates/controller/src/rules.rs').unlink()
        self.assert_refuses(names.check_added_citations, 'TEST-009: no code cites it any more')

    def test_comments_and_longer_messages_keep_no_entry(self):
        self.listed()
        for code in ['// "TEST-009"\n', '/* outer /* "TEST-009" */ nested */\n',
                     'let message = "TEST-009: longer";\n', 'let message = "\\\"TEST-009\\\"";\n']:
            with self.subTest(code=code):
                self.write('conduitd/crates/controller/src/rules.rs', code)
                self.assert_refuses(names.check_added_citations, 'TEST-009: no code cites it any more')

    def test_raw_literal_keeps_entry(self):
        self.listed()
        self.write('conduitd/crates/controller/src/rules.rs', 'let rule = r#"TEST-009"#;\n')
        self.assert_passes(names.check_added_citations)

    def test_list_gone_passes(self):
        self.write(names.DECISION_CHECKS, '// No deleted promises remain.\n')
        self.assert_passes(names.check_added_citations)
        self.assertIn('runner list is gone', self.run_check(names.check_added_citations)[1])

    def test_list_file_missing_refused(self):
        (self.root / names.DECISION_CHECKS).unlink()
        self.assert_refuses(names.check_added_citations, 'runner list file is missing')


class OrderNameTests(TrackingFixture):
    def test_owing_order_exists_and_is_not_merged(self):
        self.assert_passes(names.check_order_names)

    def test_placeholder_refused(self):
        (self.root / 'conformance/owed/v-39.yaml').rename(self.root / 'conformance/owed/v0.yaml')
        self.assert_refuses(names.check_order_names, 'v0.yaml: names no order')

    def test_merged_owing_order_refused_without_changelog(self):
        path = self.root / 'PLAN.md'
        path.write_text(path.read_text().replace('| V-39 | not started |', '| V-39 | merged (#1) |'))
        self.assert_refuses(names.check_order_names, 'names V-39, which PLAN.md section 2 marks merged')

    def test_non_id_table_adds_no_order(self):
        self.write('PLAN.md', '## 2. The orders\n| ID | State |\n| --- | --- |\n| V-12 | not started |\n'
                   '\n| Other | State |\n| --- | --- |\n| V-39 | not started |\n')
        self.assert_refuses(names.check_order_names, 'v-39.yaml: names no order')

    def test_missing_order_table_or_state_refused(self):
        for table in ['', '| ID | What |\n| --- | --- |\n| V-39 | Words |\n']:
            with self.subTest(table=table):
                self.write('PLAN.md', '## 2. The orders\n' + table)
                self.assert_refuses(names.check_order_names, 'PLAN.md:')

    def test_unknown_expected_failure_order_refused(self):
        self.expected('V-99 supplies the case.')
        self.assert_refuses(names.check_order_names, 'V-99: reason names no order')

    def test_expected_failure_order_suffixes(self):
        for reason in ['V-12 supplies the case.', 'A V-12-style case.', 'V-11s-a.']:
            with self.subTest(reason=reason):
                self.expected(reason)
                self.assert_passes(names.check_order_names)

    def test_own_changelog_with_debt_refused_then_cleared(self):
        self.owe('TEST-002', order='v-12')
        self.write('spec/changes/V-12-x.md', '- Changed: the rules (D-50).\n')
        self.assert_refuses(names.check_order_names, 'order V-12 writes its changelog')
        (self.root / 'conformance/owed/v-12.yaml').unlink()
        self.assert_passes(names.check_order_names)

    def test_modified_own_changelog_also_refused(self):
        self.write('packages/example/changes/V-12-x.md', '- Changed: the rules (D-50).\n')
        self.commit()
        self.base()
        self.owe('TEST-002', order='v-12')
        self.write('packages/example/changes/V-12-x.md', '- Changed: more rules (D-50).\n')
        self.assert_refuses(names.check_order_names, 'order V-12 writes its changelog')

    def test_longest_fragment_order_wins(self):
        self.owe('TEST-002', order='v-11')
        self.write('spec/changes/V-11s-a-x.md', '- Changed: the rules (D-50).\n')
        self.assert_passes(names.check_order_names)
        self.owe('TEST-002', order='v-11s-a')
        self.assert_refuses(names.check_order_names, 'order V-11s-a writes its changelog')

    def test_unknown_fragment_order_refused_only_when_changed(self):
        self.write('spec/changes/notes.md', '- Changed: old rules (D-50).\n')
        self.commit()
        self.base()
        self.assert_passes(names.check_order_names)
        self.write('spec/changes/notes.md', '- Changed: new rules (D-50).\n')
        self.assert_refuses(names.check_order_names, 'its name starts with no order ID')


class OwedRatchetTests(TrackingFixture):
    def test_cased_promise_cannot_gain_uncased_or_unbuilt_row(self):
        for kind in ['uncased', 'unbuilt']:
            with self.subTest(kind=kind):
                self.owe('TEST-001', kind)
                self.assert_refuses(names.check_owed_ratchet, 'a case cited this promise at the merge base')

    def test_case_removal_does_not_evade_ratchet(self):
        self.document('conformance/language/index.yaml', {'cases': []})
        self.owe('TEST-001', 'unbuilt')
        self.assert_refuses(names.check_owed_ratchet, 'a case cited this promise at the merge base')

    def test_ahead_of_build_passes(self):
        self.owe('TEST-001', 'ahead-of-build')
        self.assert_passes(names.check_owed_ratchet)

    def test_new_owed_promise_allowed_until_switch(self):
        self.write('spec/promises/new.yaml', self.promise('TEST-003'))
        self.owe('TEST-003')
        self.assert_passes(names.check_owed_ratchet)
        self.document('conformance/manifest.yaml', {'newPromisesOwed': 'refused'})
        self.assert_refuses(names.check_owed_ratchet, 'from the switch a new promise lands with its case')

    def test_policy_cannot_be_reopened(self):
        self.document('conformance/manifest.yaml', {'newPromisesOwed': 'refused'})
        self.commit()
        self.base()
        self.document('conformance/manifest.yaml', {'newPromisesOwed': 'allowed'})
        self.assert_refuses(names.check_owed_ratchet, 'went from refused to allowed')

    def test_missing_or_invalid_policy_refused(self):
        for policy in [{}, {'newPromisesOwed': 'maybe'}]:
            with self.subTest(policy=policy):
                self.document('conformance/manifest.yaml', policy)
                self.assert_refuses(names.check_owed_ratchet, 'newPromisesOwed is missing or invalid')

    def test_missing_policy_at_base_refused(self):
        self.document('conformance/manifest.yaml', {})
        self.commit()
        self.base()
        self.document('conformance/manifest.yaml', {'newPromisesOwed': 'allowed'})
        self.assert_refuses(names.check_owed_ratchet, 'conformance/manifest.yaml at the merge base')


class PromiseRewriteTests(TrackingFixture):
    def test_plain_scalar_continuation_is_compared(self):
        path = self.root / 'spec/promises/rules.yaml'
        original = path.read_text()
        path.write_text(original.replace('  then: >-\n    It works.',
                                         '  then: It works.\n    It also deletes the saved result.', 1))
        self.assert_refuses(names.check_promise_rewrites, 'TEST-001: its then changed')
        path.write_text(original.replace('  then: >-\n    It works.', '  then: It\n    works.', 1))
        self.assert_passes(names.check_promise_rewrites)

    def test_commented_and_keep_chomping_block_headers_are_read(self):
        path = self.root / 'spec/promises/rules.yaml'
        original = path.read_text()
        for header in ['>- # result', '|- # result', '>+ # result', '|+']:
            with self.subTest(header=header):
                text = original.replace('  then: >-', '  then: ' + header, 1)
                path.write_text(text)
                self.commit()
                self.base()
                self.assert_passes(names.check_promise_rewrites)
                path.write_text(text.replace('    It works.', '    It deletes the saved result.', 1))
                self.assert_refuses(names.check_promise_rewrites, 'TEST-001: its then changed')

    def test_unsupported_scalar_forms_are_refused_with_rule(self):
        path = self.root / 'spec/promises/rules.yaml'
        original = path.read_text()
        for scalar in ['  then: >2\n    It works.',
                       '  then: "It works.\n    It deletes the saved result."',
                       '  then: &value\n    It works.']:
            with self.subTest(scalar=scalar):
                path.write_text(original.replace('  then: >-\n    It works.', scalar, 1))
                output = self.assert_refuses(names.check_promise_rewrites,
                                            'TEST-001: its then cannot be read')
                self.assertIn('CONTRIBUTING rule 1', output)

    def test_rewrite_diagnostic_names_changed_fields_and_repairs(self):
        self.rewrite(then='Different result.', observable='Different observation.')
        output = self.assert_refuses(names.check_promise_rewrites, 'its then, observable changed')
        self.assertIn('change a citing case, list one as an expected failure, or add an ahead-of-build row', output)

    def test_then_rewrite_alone_refused(self):
        self.rewrite(then='It works differently.')
        self.assert_refuses(names.check_promise_rewrites, 'no citing case (example) is touched')

    def test_refolding_passes(self):
        self.rewrite(then='It\n    works.')
        self.assert_passes(names.check_promise_rewrites)

    def test_touched_case_passes_but_neighbor_does_not(self):
        self.rewrite(then='It works differently.')
        self.write('conformance/language/example-other/data.json', '{}\n')
        self.assert_refuses(names.check_promise_rewrites, 'no citing case (example) is touched')
        self.write('conformance/language/example/data.json', '{}\n')
        self.assert_passes(names.check_promise_rewrites)

    def test_expected_failure_passes(self):
        self.rewrite(then='It works differently.')
        self.expected()
        self.assert_passes(names.check_promise_rewrites)

    def test_existing_ahead_of_build_row_passes(self):
        self.owe('TEST-001', 'ahead-of-build')
        self.commit()
        self.base()
        self.rewrite(then='It works differently.')
        self.assert_passes(names.check_promise_rewrites)

    def test_uncased_rewrite_passes(self):
        self.rewrite('TEST-002', then='It works differently.')
        self.assert_passes(names.check_promise_rewrites)

    def test_literal_observable_rewrite_and_refolding(self):
        self.rewrite(scalar='|-')
        self.commit()
        self.base()
        self.rewrite(scalar='|-', observable='A different result is visible.')
        self.assert_refuses(names.check_promise_rewrites, 'its observable changed')
        self.rewrite(scalar='|-', observable='A result\n    is visible.')
        self.assert_passes(names.check_promise_rewrites)
        self.rewrite(scalar='>')
        self.assert_passes(names.check_promise_rewrites)

    def test_missing_field_names_the_block(self):
        self.write('spec/promises/rules.yaml', self.promise('TEST-001').replace('  then:', '  other:'))
        self.assert_refuses(names.check_promise_rewrites, 'spec/promises/rules.yaml:1: TEST-001: its then cannot be read')

    def test_nested_prose_is_not_a_missing_field(self):
        self.write('spec/promises/rules.yaml', self.promise(
            'TEST-001', observable='then: this is prose').replace('  then: >-', '  other: >-'))
        self.assert_refuses(names.check_promise_rewrites, 'TEST-001: its then cannot be read')

    def test_unreadable_base_field_refused(self):
        self.write('spec/promises/rules.yaml', self.promise('TEST-001').replace('  then:', '  other:'))
        self.commit()
        self.base()
        self.rewrite()
        self.assert_refuses(names.check_promise_rewrites, 'its then cannot be read at the merge base')

    def test_moved_promise_compared_by_id(self):
        (self.root / 'spec/promises/rules.yaml').unlink()
        self.write('spec/promises/moved.yaml', self.promise('TEST-001', then='Different.') + self.promise('TEST-002'))
        self.assert_refuses(names.check_promise_rewrites, 'spec/promises/moved.yaml:1: TEST-001:')

    def test_case_added_in_this_change_also_requires_rewrite_support(self):
        self.document('conformance/language/index.yaml', {'cases': []})
        self.commit()
        self.base()
        self.document('conformance/language/index.yaml', {'cases': [
            {'id': 'example', 'case': 'language/example/case.yaml', 'promises': ['TEST-001']}]})
        self.rewrite(then='Different.')
        self.assert_refuses(names.check_promise_rewrites, 'no citing case (example) is touched')

    def test_scalar_key_lines_are_read_as_written(self):
        path = self.root / 'spec/promises/rules.yaml'
        path.write_text(path.read_text().replace('  then: >-\n    It works.', '  then: "It works."'))
        self.commit()
        self.base()
        self.assert_passes(names.check_promise_rewrites)
        path.write_text(path.read_text().replace('then: "It works."', 'then: "Different."'))
        self.assert_refuses(names.check_promise_rewrites, 'its then changed')


class TrackingDiagnosticTests(TrackingFixture):
    def main_output(self):
        output = io.StringIO()
        with contextlib.redirect_stdout(output), patch.object(
                names.sys, 'argv', ['set_names.py', '--check']), patch.object(
                names, 'check', side_effect=lambda _: print('Names: Errors: 0') or 0), patch.object(
                names, 'check_promise_ids', side_effect=lambda _: print('Promise IDs: Errors: 0') or 0):
            result = names.main()
        return result, output.getvalue()

    def test_git_failure_has_command_first_stderr_line_and_tag_repair(self):
        failure = subprocess.CompletedProcess([], 128, b'', b'first diagnostic\nsecond diagnostic\n')
        with patch.object(names.subprocess, 'run', return_value=failure), self.assertRaises(ValueError) as caught:
            names.git_read('rev-parse', '--verify', 'pre-v0-reset^{commit}')
        message = str(caught.exception)
        self.assertIn('git --no-optional-locks', message)
        self.assertIn("rev-parse --verify 'pre-v0-reset^{commit}' failed: first diagnostic", message)
        self.assertNotIn('second diagnostic', message)
        self.assertIn('fetch it: git fetch origin tag pre-v0-reset', message)
        self.assertIn(names.REGISTER_RULE, message)

    def test_names_summaries_survive_tracking_read_failure(self):
        self.write('conformance/owed/v-39.yaml', 'bad JSON')
        result, output = self.main_output()
        self.assertEqual(result, 1)
        self.assertTrue(output.startswith('Names: Errors: 0\nPromise IDs: Errors: 0\n'), output)
        self.assertIn('Promise tracking: cannot read the change; Errors: 1', output)

    def test_checker_failure_uses_its_summary_label(self):
        with patch.object(names, 'check_order_names', side_effect=ValueError('PLAN.md unreadable')):
            result, output = self.main_output()
        self.assertEqual(result, 1)
        self.assertIn('Order names: cannot read the change; Errors: 1', output)
        self.assertNotIn('check_order_names:', output)


if __name__ == '__main__':
    unittest.main()
