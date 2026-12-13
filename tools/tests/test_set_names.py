"""Retired names preserve word boundaries and scopes through checks and rewrites."""

import contextlib
import importlib.util
import io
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
        self.write('spec/interface/implementation.yaml', self.current['metaPrefix'] + 'implementation\n')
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


if __name__ == '__main__':
    unittest.main()
